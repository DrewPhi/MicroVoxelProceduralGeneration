//! Load-bearing reach and pull-up trial. Compute the elbow bend from
//! the wanted shoulder-to-wrist distance. Only local torques act during
//! the maneuver. Deleting the rung drops the rig under gravity.
use super::*;
use articulation::{Handle, Scene};

/// Place a three-link arm around its target for use as a motor goal.
/// The first link is the upper arm, the last two make a straight forearm.
/// Returns the resulting end position (the request can be out of reach).
pub fn reach(chain: &Chain, root: Pose, tip: V, elbow_pole: V, out: &mut [Pose]) -> V {
    assert_eq!(chain.links.len(), 3);
    assert_eq!(out.len(), 3);
    let shoulder = root.point(chain.socket);
    let d = tip - shoulder;
    let u = d.try_normalize().unwrap_or(V::Y);
    let pole = elbow_pole
        .reject_from_normalized(u)
        .try_normalize()
        .unwrap_or_else(|| u.any_orthonormal_vector());
    let upper = chain.links[0].1;
    let lower = chain.links[1].1 + chain.links[2].1;
    let (a, b) = (upper.length(), lower.length());
    let l = d.length().clamp((a - b).abs().max(1e-8), a + b);
    let x = (a * a - b * b + l * l) / (2. * l);
    let elbow = shoulder + u * x + pole * (a * a - x * x).max(0.).sqrt();
    let end = shoulder + u * l;
    let align = |axis: V, dir: V| {
        // Hold the wrist's sideways axis near the body's side, including
        // when the arm is almost completely reversed over the head.
        let basis = |v: V| {
            let y = -v.normalize();
            let x = y
                .cross(V::Z)
                .try_normalize()
                .unwrap_or_else(|| y.any_orthonormal_vector());
            glam::DMat3::from_cols(x, y, x.cross(y))
        };
        (root.orientation
            * Q::from_mat3(&(basis(root.orientation.inverse() * dir) * basis(axis).transpose())))
        .normalize()
    };
    let q = align(lower, end - elbow);
    out[0] = Pose {
        at: elbow,
        orientation: align(upper, elbow - shoulder),
    };
    out[1] = Pose {
        at: elbow + q * chain.links[1].1,
        orientation: q,
    };
    out[2] = Pose {
        at: end,
        orientation: q,
    };
    end
}

pub const BAR: i64 = 39;
const HAND_LIMIT: f64 = 1450.;
pub struct Rack {
    pub intact: bool,
}
impl Terrain for Rack {
    fn grid(&self) -> VoxelGrid {
        VoxelGrid::DEFAULT
    }
    fn material(&self, c: Cell) -> Material {
        if c.y < 0 {
            Material::Sand
        } else if self.intact && c.x == 0 && c.y == BAR && (-10..=10).contains(&c.z) {
            Material::Stone
        } else {
            Material::Air
        }
    }
}
pub struct Hang {
    pub scene: Scene,
    pub actor: Handle,
    pub rack: Rack,
    rig: Rig,
    rest: Vec<Pose>,
    goals: Vec<Pose>,
    hands: [usize; 2],
    effort: f64,
    spread: f64,
}
impl Hang {
    pub fn new(seed: u32) -> Self {
        // Grip outside the shoulder line so the palms clear the head
        // when the elbows flex. Narrow rails instead fix the hand spacing.
        Self::with_spacing(seed, 1.)
    }
    fn with_spacing(seed: u32, spread: f64) -> Self {
        let rig = humanoid::rig(seed);
        let s = rig.pitch;
        // Centre each bar grip on a voxel beyond the shoulder. Reaching
        // for a cell boundary gives the wrist an asymmetric lever arm.
        let shoulder = rig.chains[1].socket.z.abs() / s;
        let spread = if spread > 0. {
            (shoulder + spread).floor() + 0.5 - shoulder
        } else {
            0.
        };
        let mut rest = Animal::new(rig.clone(), V::ZERO).unwrap().poses();
        let mut idx = 1 + 3 * rig.limbs.len();
        let mut hands = vec![];
        for chain in &rig.chains {
            if chain.motion == ChainMotion::ArmSwing {
                let target = chain.socket + V::new(1.5, 9.8, chain.socket.z.signum() * spread) * s;
                reach(chain, rest[0], target, -V::X, &mut rest[idx..idx + 3]);
                hands.push(idx + 2);
            }
            idx += chain.links.len();
        }
        let hands: [usize; 2] = hands.try_into().unwrap();
        let p = rest[hands[0]];
        let high = rig
            .parts()
            .nth(hands[0])
            .unwrap()
            .cells
            .iter()
            .map(|c| p.point(c.center))
            .max_by(|a, b| a.y.total_cmp(&b.y))
            .unwrap();
        let m = glam::DMat3::from_quat(p.orientation);
        let half = (m.transpose() * V::Y).abs().element_sum() * 0.5;
        let shift = V::new(0.5 * s - high.x, (BAR as f64 - half) * s - high.y, 0.);
        for p in &mut rest {
            p.at += shift;
        }
        let mut scene = Scene::default();
        let actor = scene.insert(&rig, &rest).unwrap();
        let rack = Rack { intact: true };
        for h in hands {
            let cell = Cell {
                x: 0,
                y: BAR,
                z: (rest[h].at.z / s).floor() as i64,
            };
            // A tilted palm can touch the neighboring cell along the
            // rail before its own centre reaches the bar.
            let side = if cell.z >= 0 { 1 } else { -1 };
            let contact = [0, side, -side, 2 * side, -2 * side].into_iter().any(|dz| {
                scene.grip_cell(
                    actor.part(h),
                    &rack,
                    Cell {
                        z: cell.z + dz,
                        ..cell
                    },
                    HAND_LIMIT,
                )
            });
            assert!(contact, "hand {h} cannot reach the bar for seed {seed}");
        }
        Self {
            scene,
            actor,
            rack,
            rig,
            goals: rest.clone(),
            rest,
            hands,
            effort: 0.,
            spread,
        }
    }
    pub fn loads(&self) -> [f64; 2] {
        self.hands
            .map(|h| self.scene.grip_load(self.actor.part(h)).unwrap_or(0.))
    }
    pub fn step(&mut self, pull: f64) {
        let h = self.actor;
        // A step in requested effort cannot move a shoulder target through
        // the whole reach in one tick. Reduce the closing speed as either
        // grip approaches its maximum load.
        let peak = self.loads().into_iter().fold(0., f64::max);
        let margin = (1. - peak / HAND_LIMIT).clamp(0., 1.);
        let delta = (1.5 * TICK / (6.4_f64.hypot(2.5) * self.rig.pitch)) * (2. * margin).min(1.);
        self.effort += (pull.clamp(0., 1.) - self.effort).clamp(-delta, delta);
        let pull = self.effort;
        let goals = &mut self.goals;
        goals.copy_from_slice(&self.rest);
        for (idx, &hand) in self.hands.iter().enumerate() {
            let chain = &self.rig.chains[idx + 1];
            let tip = goals[0].point(chain.socket)
                + V::new(
                    1.5 + 2.5 * pull,
                    9.8 - 6.4 * pull,
                    chain.socket.z.signum() * self.spread,
                ) * self.rig.pitch;
            reach(chain, goals[0], tip, -V::X, &mut goals[hand - 2..=hand]);
        }
        self.scene.follow(h, &goals, 170.);
        for &hand in &self.hands {
            self.scene.drive(h.part(hand), Q::IDENTITY, 4.);
        }
        self.scene.step(&self.rack);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_hands_support_weight_and_lose_it_on_deletion() {
        let mut failures = vec![];
        for seed in (0..32).chain([68, 179, 71, 73, 102, 1234, 4783, 6271, u32::MAX]) {
            let mut h = Hang::new(seed);
            let w = h.scene.mass(h.actor) * frontier_physics::GRAVITY as f64;
            let mut sum = 0.;
            let mut gap = 0f64;
            let mut height = 0.;
            let mut high = 0f64;
            for i in 0..720 {
                h.step(if i < 360 { 0. } else { 1. });
                gap = gap.max(h.scene.stats.max_joint_error);
                if (240..360).contains(&i) {
                    sum += h
                        .hands
                        .iter()
                        .map(|j| h.scene.load(h.actor.part(*j)).y)
                        .sum::<f64>()
                        / 120.;
                    height += h.scene.center(h.actor).y / 120.;
                }
                if i >= 360 {
                    high = high.max(h.scene.center(h.actor).y);
                }
            }
            let rise = high - height;
            if !(h.loads().iter().all(|l| *l > 0.)
                && (sum / w - 1.).abs() < 0.12
                && gap < 0.03
                && rise > 0.1)
            {
                failures.push(format!("seed {seed} average {:.2}x weight, height {height:.3} rise {rise:.3} gap {gap:.4} loads {:?}",sum/w,h.loads()));
            }
            h.rack.intact = false;
            h.step(0.);
            assert_eq!(h.loads(), [0., 0.]);
            let y = h.scene.center(h.actor).y;
            for _ in 0..200 {
                h.step(0.);
            }
            if h.scene.center(h.actor).y >= y - 0.1 {
                failures.push(format!("{seed} release"))
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

/// Ground bracing trial. The hands are ordinary colliders. They can slide
/// or lift off the ground and never acquire a grip.
pub struct Brace {
    pub actor: Handle,
    pub scene: Scene,
    pub hands: [usize; 2],
    rig: Rig,
    rest: Vec<Pose>,
    goals: Vec<Pose>,
}
impl Brace {
    pub fn new(seed: u32) -> Self {
        let rig = humanoid::rig(seed);
        let rest = Animal::new(rig.clone(), V::ZERO).unwrap().poses();
        let mut scene = Scene::default();
        let mut goals = rest.clone();
        let hands = Self::place(&rig, &mut goals, 0.);
        // Choose the initial trunk inclination by equating the lowest
        // finger and toe heights. Subsequent motion is torque driven.
        let bottoms = |q: Q| {
            let mut y = [f64::INFINITY; 2];
            for (i, (part, p)) in rig.parts().zip(&goals).enumerate() {
                let k = if hands.contains(&i) {
                    1
                } else if i == 3 || i == 6 {
                    0
                } else {
                    continue;
                };
                let half =
                    ((q * p.orientation).inverse() * V::Y).abs().element_sum() * rig.pitch * 0.5;
                for v in &part.cells {
                    y[k] = y[k].min((q * p.point(v.center)).y - half);
                }
            }
            y
        };
        let mut angle = [-2.1, -0.6];
        for _ in 0..30 {
            let mid = 0.5 * (angle[0] + angle[1]);
            let [toe, finger] = bottoms(Q::from_rotation_z(mid));
            angle[usize::from(finger > toe)] = mid;
        }
        let q = Q::from_rotation_z(angle[0]);
        let lift = V::Y * (rig.pitch * 0.01 - bottoms(q)[0]);
        for p in &mut goals {
            p.at = q * p.at + lift;
            p.orientation = q * p.orientation;
        }
        let actor = scene.insert(&rig, &goals).unwrap();
        Self {
            scene,
            actor,
            hands,
            goals,
            rest,
            rig,
        }
    }
    fn place(rig: &Rig, goals: &mut [Pose], extension: f64) -> [usize; 2] {
        let mut idx = 1 + 3 * rig.limbs.len();
        let mut hands = [0; 2];
        let mut arm = 0;
        for chain in &rig.chains {
            if chain.motion == ChainMotion::ArmSwing {
                let target = chain.socket
                    + V::new(
                        5.35 + 4.48 * extension,
                        0.25,
                        0.68 * chain.socket.z.signum(),
                    ) * rig.pitch;
                reach(chain, goals[0], target, -V::Y, &mut goals[idx..idx + 3]);
                hands[arm] = idx + 2;
                arm += 1;
            }
            idx += chain.links.len();
        }
        hands
    }
    pub fn step(&mut self, ground: &impl Terrain, extension: f64) {
        self.goals.copy_from_slice(&self.rest);
        Self::place(&self.rig, &mut self.goals, extension.clamp(0., 1.));
        self.scene.follow(self.actor, &self.goals, 145.);
        self.scene.step(ground);
    }
    pub fn hands_load(&self) -> [f64; 2] {
        self.hands
            .map(|i| self.scene.load(self.actor.part(i)).y.max(0.))
    }
    pub fn shoulders(&self) -> V {
        let p = self.scene.pose(self.actor.part(0));
        let mut midpoint = V::ZERO;
        for arm in self
            .rig
            .chains
            .iter()
            .filter(|c| c.motion == ChainMotion::ArmSwing)
        {
            midpoint += p.point(arm.socket) * 0.5;
        }
        midpoint
    }
}
#[test]
fn hands_support_a_pushup_without_glue() {
    for seed in [68, 0, 192, 8] {
        let mut b = Brace::new(seed);
        let ground = Rack { intact: false };
        let mut low = 0.;
        let mut high = 0.;
        let mut load = [0.; 2];
        let mut gap = 0f64;
        let w = b.scene.mass(b.actor) * frontier_physics::GRAVITY as f64;
        for t in 0..560 {
            b.step(&ground, ((t as f64 - 180.) / 146.).clamp(0., 1.));
            gap = gap.max(b.scene.stats.max_joint_error);
            if (100..180).contains(&t) {
                low += b.shoulders().y / 80.;
            }
            if t >= 440 {
                high += b.shoulders().y / 120.;
                for (x, y) in load.iter_mut().zip(b.hands_load()) {
                    *x += y / w / 120.;
                }
            }
        }
        assert!(
            load.iter().all(|&k| k > 0.12) && high - low > 0.12 && gap < 0.02,
            "trial {seed} shoulders {low:.3} to {high:.3}, weight {load:?}, gap {gap:.4}"
        );
    }
}

/// Twin overhead rails. A finite hole can open at any time. Each grip must
/// be reacquired by reaching a real solid cell before the next hand releases.
pub struct Rails {
    pub intact: bool,
}
impl Terrain for Rails {
    fn grid(&self) -> VoxelGrid {
        VoxelGrid::DEFAULT
    }
    fn material(&self, c: Cell) -> Material {
        if c.y < 0 {
            Material::Sand
        } else if self.intact
            && c.y == BAR
            && (-3..=26).contains(&c.x)
            && ((2..=4).contains(&c.z) || (-5..=-3).contains(&c.z))
        {
            Material::Stone
        } else {
            Material::Air
        }
    }
}

/// Two arms shuttle along the rails by alternating unloaded reaches and
/// two-hand pulls. Progress is measured in successful contacts, not time.
pub struct Traverse {
    pub body: Hang,
    pub rails: Rails,
    pub holds: [i64; 2],
    pub catches: usize,
    pub reaching: Option<usize>,
    settle: usize,
    missed: usize,
}
impl Traverse {
    pub fn new(seed: u32) -> Self {
        Self {
            body: Hang::with_spacing(seed, 0.),
            rails: Rails { intact: true },
            holds: [0; 2],
            catches: 0,
            reaching: None,
            settle: 0,
            missed: 0,
        }
    }
    pub fn step(&mut self) {
        let h = &mut self.body;
        let s = h.rig.pitch;
        let scene = &mut h.scene;
        let root = scene.pose(h.actor.part(0));
        let supporting = h.hands.map(|j| scene.grip_load(h.actor.part(j)).is_some());
        if supporting == [false; 2] || !self.rails.intact {
            self.reaching = None;
            scene.follow(h.actor, &h.rest, 0.);
            scene.step(&self.rails);
            return;
        }
        if self.reaching.is_none() && supporting[0] != supporting[1] {
            self.reaching = Some(usize::from(supporting[0]));
        }
        let side = self.reaching.unwrap_or(self.catches % 2);
        let active = h.actor.part(h.hands[side]);
        // Shorten the reach if the trailing hand missed the advancing
        // swing. A recovery hold beside the loaded palm restores support.
        let retry = self.missed > 72;
        let target = self.holds[1 - side] + if retry { 1 } else { 2 };
        if self.reaching.is_none()
            && self.settle >= 76
            && target <= 25
            && h.hands
                .iter()
                .all(|&i| scene.grip_load(h.actor.part(i)).is_some())
        {
            scene.release(active);
            self.reaching = Some(side);
        }
        let goals = &mut h.goals;
        goals.copy_from_slice(&h.rest);
        let mut grab = None;
        for (i, &hand) in h.hands.iter().enumerate() {
            let chain = &h.rig.chains[i + 1];
            let tip = if self.reaching == Some(i) {
                let z = (chain.socket.z / s).floor() as i64;
                grab = Some(Cell {
                    x: target,
                    y: BAR,
                    z,
                });
                let aim = V::new(target as f64 + 0.5, BAR as f64 + 0.16, z as f64 + 0.5) * s;
                goals[0].at + root.orientation.inverse() * (aim - root.at)
            } else {
                let x = if self.reaching.is_some() {
                    1.3
                } else {
                    0.65 + (self.holds[i] - self.holds[1 - i]) as f64 * 0.5
                };
                goals[0].point(chain.socket) + V::new(x, 7.3, 0.) * s
            };
            reach(chain, goals[0], tip, -V::X, &mut goals[hand - 2..=hand]);
        }
        scene.follow(h.actor, &goals, 185.);
        // Counter yaw and sideways roll through the loaded arms. A single
        // point grip would let the body spin out from under the next rail.
        let q = if root.orientation.w < 0. {
            -root.orientation
        } else {
            root.orientation
        };
        let spin = scene.spin(h.actor.part(0));
        let moment = -(q.to_scaled_axis() * V::new(210., 160., 0.) + spin * V::new(44., 42., 0.));
        let supports = if self.reaching.is_none() { 2. } else { 1. };
        for &hand in &h.hands {
            if scene.grip_load(h.actor.part(hand)).is_some() {
                scene.couple(h.actor.part(hand), moment / supports, 47.);
            }
            scene.grip_radius(h.actor.part(hand), s * 0.85);
            scene.drive(h.actor.part(hand), Q::IDENTITY, 32.);
        }
        if let Some(cell) = grab {
            let hand = h.hands[side];
            for j in hand - 2..=hand {
                scene.drive(
                    h.actor.part(j),
                    goals[if j == hand - 2 { 0 } else { j - 1 }]
                        .orientation
                        .inverse()
                        * goals[j].orientation,
                    if j == hand - 2 {
                        6.
                    } else if j == hand {
                        4.
                    } else {
                        14.
                    },
                );
            }
            let p = scene.pose(active).at;
            let remain = ((p.x / s - cell.x as f64 - 0.5).abs() - 0.7).clamp(0., 1.);
            let aim = V::new(
                cell.x as f64 + 0.5,
                BAR as f64 - 0.32 - 1.8 * remain,
                cell.z as f64 + 0.5,
            ) * s;
            scene.reach(active, p, aim, if retry { 440. } else { 350. });
        }
        scene.step(&self.rails);
        if let Some(cell) = grab {
            self.missed += 1;
            for x in [target, target - 1] {
                for z in [cell.z, cell.z + 1, cell.z - 1] {
                    if scene.grip_cell(active, &self.rails, Cell { x, z, ..cell }, HAND_LIMIT) {
                        self.holds[side] = x;
                        self.reaching = None;
                        self.settle = 0;
                        self.missed = 0;
                        self.catches += 1;
                        return;
                    }
                }
            }
        } else {
            self.settle += 1;
        }
    }
}
#[test]
fn hand_over_hand_support_moves_the_body() {
    let mut failures = Vec::new();
    for seed in [
        68, 0, 179, 1, 8, 19, 25, 35, 42, 99, 123, 1234, 4, 16, 17, 47, 91, 103, 122, 190, 218,
        317, 512, 610, 806, 2368,
    ] {
        let mut a = Traverse::new(seed);
        let start = a.body.scene.center(a.body.actor);
        let mut alone = 0;
        for _ in 0..1440 {
            a.step();
            if a.reaching.is_some() {
                alone += 1;
            }
        }
        let delta = a.body.scene.center(a.body.actor) - start;
        if !(a.catches >= 4 && delta.x > 0.45 && alone > 0 && delta.y.abs() < 0.3) {
            let hands = a
                .body
                .hands
                .map(|i| a.body.scene.pose(a.body.actor.part(i)).at / a.body.rig.pitch);
            failures.push(format!(
                "trial {seed} caught {} dx {delta:.2} active {:?} hands {hands:.2?} load {:?}",
                a.catches,
                a.reaching,
                a.body.loads()
            ));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[test]
fn losing_the_rails_releases_both_grips() {
    let mut a = Traverse::new(68);
    for _ in 0..100 {
        a.step();
    }
    a.rails.intact = false;
    let h = a.body.scene.center(a.body.actor).y;
    for _ in 0..90 {
        a.step();
    }
    assert!(a.reaching.is_none());
    assert_eq!(a.body.loads(), [0., 0.]);
    assert!(a.body.scene.center(a.body.actor).y < h - 0.2);
}
