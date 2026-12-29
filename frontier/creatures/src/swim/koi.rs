//! A three-joint tail and paired pectoral fins. The free base follows
//! total linear and angular momentum, including moving appendage inertia.
use super::{Hull, Reaction, Water, WaterLoad};
use crate::{
    anatomy::{hash, mix, pt, Paint, S},
    locomotion::{overlap, Hit},
    Cell, Chain, ChainMotion, Drive, Material, Morphology, Pose, Rig, Sample, Terrain, VoxelGrid,
    Q, TICK, V,
};
use frontier_physics::{
    contact::{Exchange, Site},
    Mass, GRAVITY,
};
use glam::DMat3 as M;

const CREAM: u32 = 0xffefce;
const INK: u32 = 0x302836;

/// Generate a large, ornamental koi on the same 6.25 cm lattice as Earth.
/// Hinges are placed on shared cell faces in the straight configuration.
/// The example has neutral buoyancy in fresh water.
pub fn rig(seed: u32) -> Rig {
    let m = Morphology::from_seed(seed);
    let vermilion = mix(0xd33c21, 0xfe8231, m.pigment);
    let gold = mix(0xffb049, 0xffdc85, m.pigment);
    let mut trunk = Paint::default();
    let shift = (hash(seed) % 3) as i32 - 1;
    trunk.loft(
        &[
            (-2, 1.72, -1.48, 1.1),
            (
                0,
                2.12 + m.stature * 0.77,
                -1.66 - m.bulk * 0.63,
                1.82 + 0.4 * m.bulk,
            ),
            (2, 2.52, -1.83 - m.build * 0.54, 1.97 + 0.28 * m.bulk),
            (4, 1.88, -1.94, 1.64),
            (5, 1.52, -1.52, 1.36),
            (6, 0.74, -1.03, 0.90),
        ],
        |x, y, z| {
            if y < 0 {
                return CREAM;
            }
            if x == 3 || (x == -1 && shift >= 0) {
                return CREAM;
            }
            if (x - 5).pow(2) + (y - 2).pow(2) + z * z < 5
                || (x - 1 - shift).pow(2) + (y - 1).pow(2) + z * z < 6
            {
                return vermilion;
            }
            if (x + 1).pow(2) + (y - 1).pow(2) + z * z <= 1 && m.pattern > 0.25 {
                return INK;
            }
            CREAM
        },
    );
    for z in [-1, 1] {
        trunk.put(5, 0, z, 0x191c2a);
        trunk.put(6, 0, z, CREAM);
        trunk.put(4, -1, z, 0xffcc99);
        trunk.put(3, 0, 2 * z, if m.pattern > 0.85 { INK } else { CREAM });
    }
    trunk.put(6, 0, 0, 0xffac74);
    trunk.put(6, -1, 0, 0xc35e37);
    for x in -1..=2 {
        trunk.put(x, 2, 0, vermilion);
        if x == 0 || x == 1 || m.ornament > 0.32 {
            trunk.put(x, 3, 0, if x == 1 { CREAM } else { gold });
        }
    }
    let mut tail = Vec::new();
    for i in 0..3 {
        let mut p = Paint::default();
        if i < 2 {
            for x in [-1, 0] {
                for y in -1..=1 {
                    p.put(
                        x,
                        y,
                        0,
                        if y < 0 || x == 0 && i == 1 {
                            CREAM
                        } else if i == 0 {
                            vermilion
                        } else {
                            gold
                        },
                    );
                }
            }
        } else {
            let high: i32 = if m.stature > 0.45 { 3 } else { 2 };
            for x in -2_i32..=1 {
                for y in -high..=high {
                    if y.abs() > 2 - x || x == -2 && y.abs() < high - 1 {
                        continue;
                    }
                    let c = if x <= -1 && y.abs() == high || x == 0 && y == 0 {
                        CREAM
                    } else if y.abs() < 2 {
                        gold
                    } else {
                        vermilion
                    };
                    p.put(x, y, 0, c);
                }
            }
        }
        let mut part = p.finish(
            ["Tail base", "Peduncle", "Forked tail"][i],
            seed.wrapping_add(i as u32),
            1000.,
        );
        for b in &mut part.cells {
            b.center.x += 0.5 * S;
        }
        tail.push((part, pt([-1., -2., -3.][i], 0., 0.)));
    }
    let mut chains = vec![Chain {
        socket: pt(-2.5, 0., 0.),
        links: tail,
        stiffness: 260.,
        motion: ChainMotion::Follow,
    }];
    for z in [-1, 1] {
        let mut p = Paint::default();
        p.put(0, 0, -z, vermilion);
        p.put(0, 0, 0, gold);
        p.put(-1, 0, 0, gold);
        p.put(-1, 0, z, CREAM);
        if m.pattern > 0.4 {
            p.put(-2, 0, z, gold);
        }
        chains.push(Chain {
            socket: pt(2., -1., 1.5 * z as f64),
            links: vec![(
                p.finish("Pectoral fin", seed, 1000.),
                pt(0., 0., 1.5 * z as f64),
            )],
            stiffness: 190.,
            motion: ChainMotion::Follow,
        });
    }
    Rig {
        pitch: S,
        trunk: trunk.finish("Koi", seed, 1000.),
        limbs: vec![],
        chains,
        clearance: 4. * S,
        stride: 0.36,
        lift: 0.2,
        swing_seconds: 0.22,
    }
}

#[derive(Clone, Copy, Debug)]
struct State {
    pose: Pose,
    v: V,
    w: V,
}
const ROOT: State = State {
    pose: Pose {
        at: V::ZERO,
        orientation: Q::IDENTITY,
    },
    v: V::ZERO,
    w: V::ZERO,
};
impl State {
    // pivot is expressed relative to the upstream segment. The child
    // offset rotates around that pivot. Both sides share point velocity.
    fn hinge(self, pivot: V, axis: V, angle: Joint, offset: V) -> Self {
        let h = self.pose.orientation * pivot;
        let q = self.pose.orientation * Q::from_axis_angle(axis, angle.q);
        let d = q * offset;
        let w = self.w + self.pose.orientation * axis * angle.dq;
        Self {
            pose: Pose {
                at: self.pose.at + h + d,
                orientation: q,
            },
            v: self.v + self.w.cross(h) + w.cross(d),
            w,
        }
    }
    fn world(self, origin: V, orientation: Q, velocity: V, spin: V) -> Self {
        let arm = orientation * self.pose.at;
        Self {
            pose: Pose {
                at: origin + arm,
                orientation: orientation * self.pose.orientation,
            },
            v: velocity + spin.cross(arm) + orientation * self.v,
            w: spin + orientation * self.w,
        }
    }
}

#[derive(Default, Clone, Copy, Debug)]
struct Joint {
    q: f64,
    dq: f64,
}
impl Joint {
    fn drive(&mut self, goal: f64, omega: f64, damping: f64) {
        let a = (goal - self.q) * omega * omega - 2. * omega * damping * self.dq;
        self.dq += a.clamp(-510., 510.) * TICK;
        self.q += TICK * self.dq;
    }
}

struct Contact {
    arm: V,
    internal: V,
    hit: Hit,
    impulse: V,
}

/// A caudal swimmer. The hull sampler can be used independently of this
/// particular five-hinge anatomy.
pub struct Swimmer {
    rig: Rig,
    hulls: [Hull; 6],
    water: Water,
    wet: f64,
    center: V,
    orientation: Q,
    velocity: V,
    angular_momentum: V,
    local: [State; 6],
    mass: f64,
    volume: f64,
    inertia: M,
    internal: V,
    joints: [Joint; 5],
    stroke: f64,
    effort: f64,
    contacts: Vec<Contact>,
}
crate::checkpoint::fields!(Joint, q, dq);
crate::checkpoint::fields!(Swimmer => Swimmer::restore_hull; wet, center, orientation, velocity,
    angular_momentum, joints, stroke, effort, water);
crate::checkpoint::fields!(Water, density, current);
impl Swimmer {
    /// Move an intact pose after a host-validated sweep.
    pub fn translate_all(&mut self, delta: V) {
        self.center += delta;
        self.contacts.clear();
    }
    fn restore_hull(&mut self) -> crate::checkpoint::Result<()> {
        if self.velocity.length() > 1e4 || self.water.density <= 0. || self.water.density > 1e5 {
            return Err("invalid swimmer state");
        }
        self.rebuild();
        if self.spin().length() > 1e6 {
            return Err("invalid swimmer spin");
        }
        Ok(())
    }
    pub fn new(rig: Rig, at: V) -> Result<Self, &'static str> {
        rig.validate()?;
        if !at.is_finite()
            || !rig.limbs.is_empty()
            || rig.chains.len() != 3
            || rig.chains[0].links.len() != 3
            || rig.chains[1].links.len() != 1
            || rig.chains[2].links.len() != 1
        {
            return Err("expected tail chain and two pectorals");
        }
        let hulls: [Hull; 6] = rig
            .parts()
            .enumerate()
            .map(|(i, p)| {
                let cd = match i {
                    0 => V::new(0.16, 0.89, 0.96),
                    1 | 2 => V::new(0.04, 0.62, 0.89),
                    3 => V::new(0.05, 0.43, 1.68),
                    _ => V::new(0.10, 1.2, 0.7),
                };
                Hull::new(p, rig.pitch, cd)
            })
            .collect::<Result<Vec<_>, _>>()?
            .try_into()
            .unwrap();
        let mass = hulls.iter().map(|h| h.mass.kg).sum();
        let volume = hulls.iter().map(|h| h.volume).sum();
        let mut s = Self {
            rig,
            hulls,
            water: Water::default(),
            wet: 0.,
            center: at,
            orientation: Q::IDENTITY,
            velocity: V::ZERO,
            angular_momentum: V::ZERO,
            local: [ROOT; 6],
            mass,
            volume,
            inertia: M::IDENTITY,
            internal: V::ZERO,
            joints: [Joint::default(); 5],
            stroke: 1.,
            effort: 0.,
            contacts: Vec::new(),
        };
        s.rebuild();
        s.center -= s.local[0].pose.at;
        Ok(s)
    }

    /// Check the authoring conventions for a new model. Existing
    /// procedural rigs and checkpoints keep their original constructor.
    pub fn from_blueprint(rig: Rig, at: V) -> Result<Self, &'static str> {
        let fish = Self::new(rig, at)?;
        // Stroke signs are defined in the rig's frame, independent of
        // the eventual world heading. Allow swept and angled appendages.
        let tail = &fish.rig.chains[0];
        if tail.socket.x >= 0. || tail.links.iter().any(|(_, d)| d.x >= 0.) {
            return Err("swimmer tail socket and links must extend towards -X");
        }
        for (fin, side) in fish.rig.chains[1..].iter().zip([-1., 1.]) {
            if side * fin.socket.z <= 0. || side * fin.links[0].1.z <= 0. {
                return Err("expected outward pectoral sockets and offsets in -Z, +Z order");
            }
        }
        fish.check_rest_volume()?;
        Ok(fish)
    }

    fn check_rest_volume(&self) -> Result<(), &'static str> {
        // At rest all five hinges have zero angle. Sweep the parallel
        // cubes along X before world placement, once per construction.
        // Rounding to a grid would miss fractional interpenetration or
        // incorrectly reject a fin sharing only a face with the body.
        let mut centers = Vec::new();
        for (part, link) in self.rig.parts().zip(&self.local) {
            for b in &part.cells {
                let p = link.pose.point(b.center) / self.rig.pitch;
                if !p.is_finite() {
                    return Err("invalid swimmer rest geometry");
                }
                centers.push(p);
            }
        }
        centers.sort_unstable_by(|a, b| a.x.total_cmp(&b.x));
        const EDGE: f64 = 1. - 1e-9;
        for (i, p) in centers.iter().enumerate() {
            for q in &centers[i + 1..] {
                if q.x - p.x >= EDGE {
                    break;
                }
                if (q.y - p.y).abs() < EDGE && (q.z - p.z).abs() < EDGE {
                    return Err("overlapping swimmer cells would displace water twice at rest");
                }
            }
        }
        Ok(())
    }

    /// Set an initial heading around +Y, preserving the spawn point.
    pub fn facing(mut self, heading: f64) -> Self {
        assert!(heading.is_finite());
        let at = self.body().at;
        let rotation = Q::from_rotation_y(heading);
        self.angular_momentum = (rotation * self.orientation.inverse()) * self.angular_momentum;
        self.orientation = rotation;
        self.center = at - self.orientation * self.local[0].pose.at;
        self
    }
    pub fn body(&self) -> Pose {
        self.pose(self.local[0])
    }
    fn pose(&self, link: State) -> Pose {
        Pose {
            at: self.center + self.orientation * link.pose.at,
            orientation: self.orientation * link.pose.orientation,
        }
    }
    pub fn poses(&self) -> Vec<Pose> {
        self.local.iter().map(|s| self.pose(*s)).collect()
    }
    pub fn poses_into(&self, poses: &mut Vec<Pose>) {
        poses.clear();
        poses.extend(self.local.iter().map(|s| self.pose(*s)));
    }
    /// World velocity at this part's pose origin and its angular velocity,
    /// including the relative motion of the tail and pectoral fins.
    pub fn part_twist(&self, local: usize) -> (V, V) {
        let s = self.local[local].world(self.center, self.orientation, self.velocity, self.spin());
        (s.v, s.w)
    }
    pub fn velocity(&self) -> V {
        self.velocity
    }
    pub fn center(&self) -> V {
        self.center
    }
    pub fn mass(&self) -> f64 {
        self.mass
    }
    pub fn rig(&self) -> &Rig {
        &self.rig
    }
    pub fn wet(&self) -> f64 {
        self.wet
    }
    pub fn set_current(&mut self, v: V) {
        self.water.current = v;
    }
    pub fn push(&mut self, point: V, impulse: V) {
        self.velocity += impulse / self.mass;
        self.angular_momentum += (point - self.center).cross(impulse);
    }
    /// Current whole-body inertia about the moving centre of mass.
    pub fn world_inertia(&self) -> M {
        let q = M::from_quat(self.orientation);
        q * self.inertia * q.transpose()
    }
    pub fn spin(&self) -> V {
        self.orientation
            * (self.inertia.inverse()
                * (self.orientation.inverse() * self.angular_momentum - self.internal))
    }
    // Relative joint velocities contribute internal angular momentum h.
    // Solve L = I·omega + h about the whole fish's moving centroid.
    fn rebuild(&mut self) {
        self.local[0] = ROOT;
        let chain = &self.rig.chains[0];
        let mut pivot = chain.socket;
        for (i, (_, delta)) in chain.links.iter().enumerate() {
            let d = if i == 0 { *delta } else { *delta - pivot };
            self.local[i + 1] = self.local[i].hinge(pivot, V::Y, self.joints[i], d);
            pivot = d;
        }
        for i in 0..2 {
            let c = &self.rig.chains[i + 1];
            self.local[i + 4] = ROOT.hinge(c.socket, V::X, self.joints[i + 3], c.links[0].1);
        }
        let mut total = Mass::point(0., V::ZERO);
        let mut momentum = V::ZERO;
        let mut angular = V::ZERO;
        for (link, hull) in self.local.iter().zip(&self.hulls) {
            let arm = link.pose.orientation * hull.mass.center;
            let q = M::from_quat(link.pose.orientation);
            let m = Mass {
                kg: hull.mass.kg,
                center: link.pose.at + arm,
                inertia: q * hull.mass.inertia * q.transpose(),
            };
            let p = (link.v + link.w.cross(arm)) * m.kg;
            total = total.join(m);
            momentum += p;
            angular += m.inertia * link.w + m.center.cross(p);
        }
        self.internal = angular - total.center.cross(momentum);
        self.inertia = total.inertia;
        for link in &mut self.local {
            link.pose.at -= total.center;
            link.v -= momentum / self.mass;
        }
    }
    fn stroke(&mut self, drive: Drive) {
        let desired = (drive.velocity - self.water.current).dot(self.orientation * V::X);
        let speed = (self.velocity - self.water.current).dot(self.orientation * V::X);
        let command = if drive.enabled && desired > 0.01 {
            (0.68 * desired + (desired - speed) * 1.5).clamp(0., 1.) * self.wet
        } else {
            0.
        };
        self.effort += (command - self.effort) * (TICK * 10.);
        // Switch antagonistic muscles at the end of an actual stroke.
        // Distal joints follow the upstream bend through damped elasticity.
        let a = self.effort;
        if self.joints[0].q * self.stroke > 0.40 * a.max(0.1) {
            self.stroke *= -1.;
        }
        self.joints[0].drive(0.70 * a * self.stroke, 22., 0.78);
        for i in 1..3 {
            self.joints[i].drive((1.25 * self.joints[i - 1].q).clamp(-1.2, 1.2), 32., 0.64);
        }
        for i in 0..2 {
            let side = if i == 0 { -1. } else { 1. };
            let goal = if drive.enabled {
                (drive.velocity.y - self.velocity.y).clamp(-0.5, 0.5) * side - 0.13 * side
            } else {
                0.
            };
            self.joints[3 + i].drive(goal, 18., 0.8);
        }
    }
    pub fn step(&mut self, terrain: &impl Terrain, drive: Drive) {
        self.step_with_reactions(terrain, drive, |_| {});
    }
    /// Report the impulses on the water, including those from steering
    /// fins. Do not update incident water until every body has stepped.
    pub fn step_with_reactions(
        &mut self,
        terrain: &impl Terrain,
        drive: Drive,
        mut react: impl FnMut(Reaction),
    ) {
        self.stroke(drive);
        self.rebuild();
        let spin = self.spin();
        let mut force = -V::Y * (self.mass * GRAVITY as f64);
        let mut moment = V::ZERO;
        let mut volume = 0.;
        let mut loads = [WaterLoad::default(); 6];
        self.contacts.clear();
        for (i, part) in self.rig.parts().enumerate() {
            let s = self.local[i].world(self.center, self.orientation, self.velocity, spin);
            let h = self.hulls[i].load(terrain, self.water, part, s.pose, s.v, s.w);
            loads[i] = h;
            if let Some(r) = h.reaction(i, s.pose.at, self.water) {
                react(r);
            }
            force += h.force;
            moment += h.torque + (s.pose.at - self.center).cross(h.force);
            volume += h.volume;
            for b in &part.cells {
                let p = s.pose.point(b.center);
                if let Some(hit) = overlap(terrain, p, self.rig.pitch * 0.5) {
                    let arm = p - self.center;
                    let internal = s.v + s.w.cross(p - s.pose.at) - self.velocity - spin.cross(arm);
                    self.contacts.push(Contact {
                        arm,
                        internal,
                        hit,
                        impulse: V::ZERO,
                    });
                }
            }
        }
        self.wet = (volume / self.volume).clamp(0., 1.);
        if drive.enabled && self.wet > 0. {
            self.trim(drive, spin, &loads, &mut force, &mut moment, &mut react);
        }
        let basis = M::from_quat(self.orientation);
        let inv = basis * self.inertia.inverse() * basis.transpose();
        self.velocity += force * (TICK / self.mass);
        self.angular_momentum += moment * TICK;
        let mut omega = self.spin();
        let mut correction = V::ZERO;
        for c in &self.contacts {
            correction += c.hit.n * (c.hit.depth - correction.dot(c.hit.n)).max(0.);
        }
        if !self.contacts.is_empty() {
            for _ in 0..8 {
                for c in &mut self.contacts {
                    let mut site = Site {
                        arm: c.arm,
                        velocity: self.velocity + omega.cross(c.arm) + c.internal,
                        inverse_mass: 1. / self.mass,
                        inverse_inertia: inv,
                    };
                    site.velocity -= site.response(c.impulse);
                    let next = Exchange::stop(site, Site::FIXED, c.hit.n, c.hit.grip).impulse;
                    let j = next - c.impulse;
                    c.impulse = next;
                    self.velocity += j / self.mass;
                    self.angular_momentum += c.arm.cross(j);
                    omega += inv * c.arm.cross(j);
                }
            }
        }
        self.center += correction + self.velocity * TICK;
        self.orientation = (Q::from_scaled_axis(omega * TICK) * self.orientation).normalize();
    }

    // Mean lift and sidewash generated by the paired pectorals and tail.
    // Distribute the request over submerged fins only. No axial thrust
    // is available here. Only resistance to moving tail surfaces supplies it.
    fn trim(
        &self,
        drive: Drive,
        spin: V,
        h: &[WaterLoad; 6],
        force: &mut V,
        moment: &mut V,
        react: &mut impl FnMut(Reaction),
    ) {
        let q = self.orientation;
        let pitch = drive.velocity.y.clamp(-0.50, 0.50);
        let target = Q::from_rotation_y(drive.heading) * Q::from_rotation_z(pitch);
        let error = (q.inverse() * target).to_scaled_axis();
        let desired = self.inertia * (error * 41. - q.inverse() * spin * 6.);
        let f = (q.inverse() * (drive.velocity - self.velocity)) * self.mass * 4.;
        let f = V::new(0., f.y, f.z);
        let r = self.rig.pitch * 5.;
        let mut arms = [V::ZERO; 3];
        let mut limits = [0.; 3];
        let mut bound = 0.;
        for i in 0..3 {
            let j = 3 + i;
            if h[j].volume > 0. {
                let center = self.local[j].pose.at + q.inverse() * h[j].first_moment / h[j].volume;
                arms[i] = center / r;
                limits[i] =
                    0.5 * self.water.density * h[j].volume / self.rig.pitch * 1.75_f64.powi(2);
                bound += 1. + arms[i].length_squared();
            }
        }
        if bound <= 0. {
            return;
        }
        let mut loads = [V::ZERO; 3];
        for _ in 0..18 {
            let mut df = f;
            let mut dm = desired / r;
            for i in 0..3 {
                df -= loads[i];
                dm -= arms[i].cross(loads[i]);
            }
            for i in 0..3 {
                let delta = (df + dm.cross(arms[i])) / bound;
                loads[i] = (loads[i] + delta.with_x(0.)).clamp_length_max(limits[i]);
            }
        }
        for i in 0..3 {
            let applied = q * loads[i];
            if applied != V::ZERO {
                react(Reaction {
                    part: 3 + i,
                    at: self.center + q * (arms[i] * r),
                    dynamic: -applied * TICK,
                    pressure: V::ZERO,
                    couple: V::ZERO,
                });
            }
            *force += applied;
            *moment += q * (arms[i].cross(loads[i]) * r);
        }
    }
}

/// Live and recorded tank. The top layer of water is y=31, with air above.
pub struct Pond;
impl Terrain for Pond {
    fn grid(&self) -> VoxelGrid {
        VoxelGrid::DEFAULT
    }
    fn may_block(&self, lo: V, _hi: V) -> bool {
        lo.y <= 0.
    }
    fn material(&self, c: Cell) -> Material {
        if c.y < 0 {
            Material::Sand
        } else if c.y < 32 {
            Material::Water
        } else {
            Material::Air
        }
    }
}

/// 150 samples at 30 fps. Water occupies 0..32 cells above a sandy bed.
pub fn demo(seed: u32, case: usize) -> Vec<Sample> {
    demo_rig(&rig(seed), case)
}

/// Run the same cruise, dive or current study on a validated swimmer rig.
/// The caller keeps the original rig for rendering the returned poses.
pub fn demo_rig(rig: &Rig, case: usize) -> Vec<Sample> {
    let mut a = Swimmer::new(rig.clone(), V::Y * if case == 1 { 1.44 } else { 0.94 }).unwrap();
    let mut frames = Vec::with_capacity(150);
    for frame in 0..150 {
        let (cue, speed, vertical, heading, enabled) = match case {
            0 if frame < 100 => ("Tail strokes", 0.95, 0., 0., true),
            0 => ("Gliding", 0., 0., 0., false),
            1 if frame < 60 => ("Diving", 0.68, -0.35, 0., true),
            1 => ("Rising", 0.66, 0.38, 0., true),
            2 if frame < 45 => ("Drifting", 0., 0., 0., false),
            2 => ("Turning upstream", 0.82, 0., 0.95, true),
            _ => panic!("unknown swimming scenario"),
        };
        if case == 2 {
            a.set_current(V::Z * 0.36);
        }
        let direction = Q::from_rotation_y(heading) * V::X;
        let drive = Drive {
            velocity: direction * speed + V::Y * vertical,
            heading,
            gaze: direction,
            enabled,
        };
        for _ in 0..8 {
            a.step(&Pond, drive);
        }
        frames.push(Sample {
            poses: a.poses(),
            loads: vec![],
            speed: a.velocity.length(),
            cue,
        });
    }
    frames
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn turning_fins_return_the_opposite_linear_and_angular_impulse() {
        let mut fish = Swimmer::new(rig(68), V::Y).unwrap().facing(-0.4);
        fish.set_current(V::Z * 0.13);
        let mut sidewash = 0.;
        for _ in 0..160 {
            let p = fish.center();
            let momentum = fish.velocity() * fish.mass();
            let angular = fish.angular_momentum;
            let mut reaction = V::ZERO;
            let mut moment = V::ZERO;
            fish.step_with_reactions(
                &Pond,
                Drive {
                    velocity: V::new(0.78, 0.11, -0.28),
                    heading: 0.6,
                    ..Drive::default()
                },
                |load| {
                    reaction += load.impulse();
                    moment += load.angular_about(p);
                    if load.part >= 3 && load.pressure == V::ZERO {
                        sidewash += load.dynamic.length();
                    }
                },
            );
            assert!(fish.contacts.is_empty());
            let gravity = -V::Y * (fish.mass() * GRAVITY as f64 * TICK);
            let delta = fish.velocity() * fish.mass() - momentum - gravity;
            assert!((delta + reaction).length() < 1e-10);
            assert!((fish.angular_momentum - angular + moment).length() < 1e-10);
        }
        assert!(sidewash > 0.1);
    }
}
