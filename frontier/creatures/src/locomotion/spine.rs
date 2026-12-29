//! Legless locomotion. A wave of *preferred joint angles* moves toward
//! the tail. Only contact friction and obstacles can turn that internal
//! work into translation. A detached or airborne body cannot swim in air.
use super::*;
use std::f64::consts::TAU;

impl Foot {
    // Keep the original leg bind coordinates while moving its frame
    // with the supporting vertebra. Applies equally to IK and reach stops.
    pub(super) fn frame(&self, body: Pose, links: &[Link]) -> Pose {
        let Some((index, bind)) = self.mount else {
            return body;
        };
        let p = links[index].pose;
        Pose {
            at: p.point(-bind),
            orientation: p.orientation,
        }
    }
}

/// On a legged spine the alternating stance supplies the oscillation.
/// Fore and hind contacts contribute opposite twist. Loaded uphill
/// hind feet raise the hips. The last segment lags a turn.
pub(super) fn loaded_bend(rig: &Rig, feet: &[Foot], body: Pose, spin: V) -> Q {
    let mut shear = 0.;
    let mut rise = 0.;
    let mut weight: f64 = 0.;
    for (leg, f) in rig.limbs.iter().zip(feet).filter(|(_, f)| f.supporting()) {
        let deflection = body.orientation.inverse() * (f.at - body.at) - leg.rest;
        let side = if f.mount.is_some() { -1. } else { 1. };
        shear += deflection.x * leg.socket.z.signum() * side;
        rise += deflection.y * side;
        weight += 1.;
    }
    let scale = rig.stride * weight.max(1.);
    let yaw = shear / scale - spin.y * rig.swing_seconds;
    Q::from_rotation_y(yaw.clamp(-0.38, 0.38))
        * Q::from_rotation_z((rise / scale).clamp(-0.22, 0.22))
}

#[derive(Clone, Copy, Default)]
struct Node {
    old: V,
    at: V,
    inv_mass: f64,
    length: f64,
    target: f64,
}

fn distance(a: &mut Node, b: &mut Node, length: f64) {
    let d = a.at - b.at;
    let error = d - length * d.try_normalize().unwrap_or(V::X);
    let correction = error / (a.inv_mass + b.inv_mass);
    a.at -= a.inv_mass * correction;
    b.at += b.inv_mass * correction;
}

// Signed angle between the two forward tangents about +Y. Project the
// constraint along its three mass-weighted gradients. Their sum vanishes,
// even when the vertebrae differ in length, density or occupied volume.
fn bend(a: &mut Node, b: &mut Node, c: &mut Node, gain: f64) {
    let x = flat(a.at - b.at);
    let y = flat(b.at - c.at);
    if x.length_squared() < 0.04 * b.length.powi(2) || y.length_squared() < 0.04 * c.length.powi(2)
    {
        return;
    }
    let angle = x.cross(y).y.atan2(x.dot(y));
    let ga = -V::Y.cross(x) / x.length_squared();
    let gc = -V::Y.cross(y) / y.length_squared();
    let gb = -(ga + gc);
    let inverse = a.inv_mass * ga.length_squared()
        + b.inv_mass * gb.length_squared()
        + c.inv_mass * gc.length_squared();
    // Passive stop remains even if motor power is lost.
    let stop = angle - angle.clamp(-1.12, 1.12);
    let correction = (gain * (b.target - angle) - 0.35 * stop).clamp(-0.055, 0.055) / inverse;
    a.at += ga * (a.inv_mass * correction);
    b.at += gb * (b.inv_mass * correction);
    c.at += gc * (c.inv_mass * correction);
}

fn ground(
    terrain: &impl Terrain,
    part: &Part,
    pitch: f64,
    pose: &mut Pose,
    mut velocity: V,
    sliding: bool,
) -> V {
    let tangent = pose.orientation * V::X;
    for _ in 0..3 {
        let Some(h) = part
            .cells
            .iter()
            .filter_map(|cell| overlap(terrain, pose.point(cell.center), pitch * 0.5))
            .max_by(|a, b| a.depth.total_cmp(&b.depth))
        else {
            break;
        };
        pose.at += h.n * h.depth;
        let load = (-velocity.dot(h.n)).max(0.);
        velocity += h.n * load;
        // Wide belly scales slide along the spine much more readily
        // than across it. Bound the total impulse by the surface grip.
        let axis = tangent.reject_from_normalized(h.n).normalize_or_zero();
        let along = axis * velocity.dot(axis);
        let across = velocity.reject_from_normalized(h.n) - along;
        let limit = load * h.grip;
        let drag = if sliding { 0.06 } else { 1. };
        velocity -= (across + along.clamp_length_max(drag * limit)).clamp_length_max(limit);
        if h.depth < pitch * 1e-8 {
            break;
        }
    }
    velocity
}

impl Animal {
    /// Apply hydrodynamic impulses at the point masses. Each entry
    /// corresponds to exactly one published voxel part.
    pub(crate) fn wet_spine(&mut self, impulses: &[V]) {
        debug_assert!(self.rig.is_crawler());
        debug_assert_eq!(impulses.len(), self.links.len() + 1);
        let velocities = std::iter::once(&mut self.velocity)
            .chain(self.links.iter_mut().map(|l| &mut l.velocity));
        for ((v, part), j) in velocities.zip(self.rig.parts()).zip(impulses) {
            *v += *j / part.mass(self.rig.pitch);
        }
    }

    // Rig::validate permits at most 24 links plus the head.
    pub(crate) const CRAWLER_NODES: usize = 25;

    // A spine link is a point mass. Its orientation follows the neighbouring
    // tangents, so this impulse has no separate angular response. Break ties
    // toward the head, identically during prediction and application.
    pub(crate) fn crawler_site(&self, point: V) -> (usize, Site) {
        debug_assert!(self.rig.is_crawler());
        let mut nearest = (self.body.at - point).length_squared();
        let mut node = 0;
        for (i, l) in self.links.iter().enumerate() {
            let d = (l.pose.at - point).length_squared();
            if d < nearest {
                nearest = d;
                node = i + 1;
            }
        }
        let (velocity, part) = if node == 0 {
            (self.velocity, &self.rig.trunk)
        } else {
            (
                self.links[node - 1].velocity,
                &self.rig.chains[0].links[node - 1].0,
            )
        };
        (
            node,
            Site {
                velocity,
                inverse_mass: part.mass(self.rig.pitch).recip(),
                ..Site::FIXED
            },
        )
    }

    pub(super) fn push_crawler(&mut self, point: V, impulse: V) {
        let (node, site) = self.crawler_site(point);
        let v = if node == 0 {
            &mut self.velocity
        } else {
            &mut self.links[node - 1].velocity
        };
        *v += impulse * site.inverse_mass;
    }

    pub(super) fn crawl(&mut self, terrain: &impl Terrain, drive: Drive) {
        let chain = &self.rig.chains[0];
        let pitch = self.rig.pitch;
        let n = self.links.len() + 1;
        let mut scratch = [Node::default(); Self::CRAWLER_NODES];
        let nodes = &mut scratch[..n];
        let mut momentum = V::ZERO;
        let mut arc = 0.;
        for (i, (node, part)) in nodes.iter_mut().zip(self.rig.parts()).enumerate() {
            let (p, v, length) = if i == 0 {
                (self.body.at, self.velocity, 0.)
            } else {
                let l = &self.links[i - 1];
                (l.pose.at, l.velocity, -chain.links[i - 1].1.x)
            };
            node.old = p;
            node.length = length;
            arc += length;
            let mass = part.mass(pitch);
            node.inv_mass = mass.recip();
            momentum += v * mass;
            node.at = v;
        }
        let command = if drive.enabled {
            flat(drive.velocity)
        } else {
            V::ZERO
        };
        let speed = command.length();
        let wavelength = arc.min(self.rig.stride * 3.).max(arc / (n - 1) as f64 * 5.);
        let frequency = (speed / (0.65 * self.rig.stride)).min(0.62 / self.rig.swing_seconds);
        let effort = (speed * self.rig.swing_seconds / self.rig.stride * 8.).min(1.);
        self.double_support = (self.double_support + TICK * TAU * frequency) % TAU;
        let course = flat(nodes[0].old - nodes[n - 1].old);
        let yaw_error = course.cross(command).y.atan2(course.dot(command));
        let steering = -yaw_error.clamp(-1., 1.) * 3. / n as f64;
        let mut position = 0.;
        for node in &mut *nodes {
            position += node.length;
            let phase = self.double_support - TAU * position / wavelength;
            let turn = (TAU / wavelength).powi(2) * node.length * self.rig.lift;
            node.target = effort * (turn.min(0.64) * phase.sin() + steering);
            // Dampen only relative motion. Uniformly translating the
            // whole chain must leave the solve unchanged.
            let v = node.at.lerp(momentum / self.mass, 0.019);
            node.at = node.old + (v - V::Y * (G * TICK)) * TICK;
        }

        let gain = if drive.enabled {
            chain.stiffness * 0.0015
        } else {
            0.
        };
        for pass in 0..8 {
            // Reverse the sweep to avoid biasing the nose or tail.
            for j in 1..n - 1 {
                let i = if pass % 2 == 0 { j } else { n - 1 - j };
                let [a, b, c] = &mut nodes[i - 1..=i + 1] else {
                    unreachable!()
                };
                bend(a, b, c, gain);
            }
            for j in 1..n {
                let i = if pass % 2 == 0 { j } else { n - j };
                let [a, b] = &mut nodes[i - 1..=i] else {
                    unreachable!()
                };
                let length = b.length;
                distance(a, b, length);
            }
            if pass % 2 == 1 {
                for i in 2..n {
                    let (before, tail) = nodes.split_at_mut(i);
                    for a in &mut before[..i - 1] {
                        if a.at.distance_squared(tail[0].at) < pitch * pitch {
                            distance(a, &mut tail[0], pitch);
                        }
                    }
                }
            }
        }

        for (i, (node, part)) in nodes.iter().zip(self.rig.parts()).enumerate() {
            let axis = nodes[i.saturating_sub(1)].at - nodes[(i + 1).min(n - 1)].at;
            let yaw = Q::from_rotation_y((-axis.z).atan2(axis.x));
            let orientation = yaw * Q::from_rotation_z(axis.y.atan2(flat(axis).length()));
            let mut pose = Pose {
                at: node.at,
                orientation,
            };
            let velocity = ground(
                terrain,
                part,
                pitch,
                &mut pose,
                (node.at - node.old) / TICK,
                speed > 0.,
            );
            if i == 0 {
                self.spin = (orientation * self.body.orientation.inverse()).to_scaled_axis() / TICK;
                self.body = pose;
                self.velocity = velocity;
            } else {
                let link = &mut self.links[i - 1];
                link.pose = pose;
                link.velocity = velocity;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blueprint::{Blueprint, ADDER, NEWT};

    struct Plain(Material);
    impl Terrain for Plain {
        fn grid(&self) -> VoxelGrid {
            VoxelGrid::DEFAULT
        }
        fn material(&self, c: Cell) -> Material {
            if c.y < 0 {
                self.0
            } else {
                Material::Air
            }
        }
    }

    fn spawn(text: &str) -> Animal {
        let r = Blueprint::parse(text).unwrap().build(7, 0.0625).unwrap();
        let at = V::Y * r.clearance;
        Animal::new(r, at).unwrap()
    }

    fn center(a: &Animal) -> V {
        a.rig()
            .parts()
            .zip(a.poses())
            .map(|(part, p)| p.at * part.mass(a.rig().pitch))
            .sum::<V>()
            / a.mass()
    }

    #[test]
    fn axial_wave_needs_traction_and_retains_length() {
        let mut a = spawn(ADDER);
        let mut airborne = spawn(ADDER);
        let mut passive = spawn(ADDER);
        let initial = center(&a);
        let command = Drive {
            velocity: V::X * 0.41,
            ..Drive::default()
        };
        let mut worst: f64 = 0.;
        for _ in 0..360 {
            a.step(&Plain(Material::Sand), command);
            airborne.step(&Plain(Material::Air), command);
            passive.step(
                &Plain(Material::Sand),
                Drive {
                    enabled: false,
                    ..command
                },
            );
            for pair in a.poses().windows(2) {
                let gap = pair[0].at.distance(pair[1].at) / a.rig().pitch;
                worst = worst.max((gap - 1.).abs());
            }
        }
        let movement = center(&a) - initial;
        assert!(
            movement.x > 0.2 && movement.x > movement.z.abs(),
            "movement {movement:?}"
        );
        assert!(worst < 0.05, "relative segment length error {worst}");
        assert!(flat(center(&airborne) - initial).length() < 1e-8);
        assert!((center(&passive) - initial).length() < 1e-8);
    }

    #[test]
    fn distributed_spine_impulse_and_fluid_reaction_balance() {
        let mut a = spawn(ADDER);
        let tail = a.links.last().unwrap().pose.at;
        let impulse = V::Z * 0.03;
        a.push(tail, impulse);
        assert_eq!(a.velocity(), V::ZERO);
        assert!(a.links.last().unwrap().velocity.z > 0.);
        let mut scene = crate::articulation::Scene::default();
        let handle = scene.insert_animal(&a).unwrap();
        assert!((scene.momentum(handle, tail).0 - impulse).length() < 1e-10);
        scene.resume_animal(handle, &mut a).unwrap();
        assert_eq!(a.velocity(), V::ZERO);
        let mut water = V::ZERO;
        let mut parts = 0;
        // The body starts exactly on the surface. Move all parts into
        // the same water half-space before sampling buoyancy and drag.
        a.translate_all(-V::Y);
        let mut p = crate::swim::Paddler::from_animal(a).unwrap();
        p.step_with_reactions(&Plain(Material::Water), Drive::default(), |r| {
            parts += 1;
            water += r.impulse();
        });
        let a = p.animal();
        let momentum = std::iter::once(a.velocity())
            .chain(a.secondary_velocities())
            .zip(a.rig().parts())
            .map(|(v, part)| v * part.mass(a.rig().pitch))
            .sum::<V>();
        assert_eq!(parts, a.rig().parts().count());
        assert!(p.displaced_mass() > a.mass());
        assert!((momentum + water - impulse + V::Y * (a.mass() * G * TICK)).length() < 1e-8);
    }

    #[test]
    fn mounted_hips_follow_the_same_vertebra_in_both_solvers() {
        let mut a = spawn(NEWT);
        let mut scene = crate::articulation::Scene::default();
        let h = scene.insert(a.rig(), &a.poses()).unwrap();
        let leg = 2;
        let (index, bind) = a.feet[leg].mount.unwrap();
        let parent = 1 + a.feet.len() * 3 + index;
        assert_eq!(scene.attached_parent(h.part(1)), Some(h.part(0)));
        assert_eq!(
            scene.attached_parent(h.part(1 + leg * 3)),
            Some(h.part(parent))
        );
        // Save far from the bind position. The hind hips precede
        // their vertebra in the snapshot.
        let mut displaced = crate::articulation::Scene::default();
        let mut poses = a.poses();
        for p in &mut poses {
            p.at += V::X * 560.;
        }
        let moved = displaced.insert(a.rig(), &poses).unwrap();
        let mut snapshot = Vec::new();
        displaced.write_fall(moved, &mut snapshot);
        scene.read_fall(h, &mut snapshot.as_slice()).unwrap();
        assert_eq!(scene.pose(h.part(parent)).at, poses[parent].at);
        let command = Drive {
            velocity: V::X * 0.35,
            ..Drive::default()
        };
        let mut flex: f64 = 0.;
        for _ in 0..240 {
            a.step(&Plain(Material::Sand), command);
            let poses = a.poses();
            let hip = poses[parent].point(a.rig().limbs[leg].socket - bind);
            flex = flex.max(hip.distance(a.body().point(a.rig().limbs[leg].socket)));
            assert!(hip.distance(poses[1 + leg * 3].at) < 1e-8);
        }
        assert!(flex > a.rig().pitch * 0.02, "flex {flex}");
    }

    #[test]
    fn rebase_preserves_mid_swing_pose_and_world_targets() {
        let mut a = spawn(NEWT);
        let delta = V::new(5200., -35., 6000.);
        let leaf = V::new(0.4, 0.12, 0.2);
        a.browse = Some(leaf);
        a.feet[0].swing = Some(Swing {
            from: a.feet[0].at,
            to: a.feet[0].at + V::X * 0.13,
            t: 0.04,
            duration: 0.15,
            peak: 0.12,
        });
        a.feet[1].knee_floor = Some(0.16);
        let before = a.poses();
        let goal = a.feet[0].swing.unwrap().goal();
        a.translate_all(delta);
        for (p, q) in before.iter().zip(a.poses()) {
            assert!((p.at + delta).distance(q.at) < 1e-9);
        }
        assert!((goal + delta).distance(a.feet[0].swing.unwrap().goal()) < 1e-9);
        assert_eq!(a.browse, Some(leaf + delta));
        assert_eq!(a.feet[1].knee_floor, Some(0.16 + delta.y));
    }

    #[test]
    fn invalid_spine_cannot_dispatch_to_crawler() {
        let mut r = spawn(ADDER).rig().clone();
        r.chains[0].links[0].1.x *= -1.;
        assert!(r.validate().is_err());
        assert!(Blueprint::parse(&ADDER.replace("spine", "follow")).is_err());
        let mut r = spawn(ADDER).rig().clone();
        r.chains[0].links.truncate(4);
        assert!(r.validate().is_err());
    }
}
