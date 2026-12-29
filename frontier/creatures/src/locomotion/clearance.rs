//! Clearance constraints for the reduced walking rig.
//!
//! Only the root and feet have independent momenta. Solve other internal
//! contacts in joint space, keeping the sockets and the planted feet
//! fixed. Poses computed here also feed water sampling, external contacts
//! and any subsequent handoff to the fully articulated solver.
use super::*;

#[derive(Default)]
struct Contact {
    point: V,
    n: V,
    depth: f64,
}

#[derive(Clone, Copy)]
struct Solid<'a> {
    part: &'a Part,
    pose: Pose,
    bounds: Bounds,
}

impl<'a> Solid<'a> {
    fn new(part: &'a Part, local: Bounds, pose: Pose) -> Self {
        Self {
            part,
            pose,
            bounds: local.world(pose),
        }
    }

    // Inscribed spheres, as in the native terrain solve, with a little
    // compliance between overlapping layers of fur or clothing. Narrow
    // phase is evaluated only where two world-space envelopes intersect.
    fn contacts(&self, against: &[Solid], pitch: f64, best: &mut Contact) {
        let gap = 0.88 * pitch;
        let half = self.bounds.half - V::splat(pitch - gap);
        for other in against {
            if (self.bounds.at - other.bounds.at)
                .abs()
                .cmpge(half + other.bounds.half)
                .any()
            {
                continue;
            }
            let remaining = gap - best.depth;
            if remaining <= 0. {
                break;
            }
            let mut d2 = remaining * remaining;
            let mut nearest = V::ZERO;
            let mut at = V::ZERO;
            let inv = other.pose.orientation.inverse();
            let half = other.bounds.half + V::splat(remaining - pitch * 0.5);
            for block in &self.part.cells {
                let world = self.pose.point(block.center);
                if (world - other.bounds.at).abs().cmpge(half).any() {
                    continue;
                }
                let local = inv * (world - other.pose.at);
                for target in &other.part.cells {
                    let diff = local - target.center;
                    let sq = diff.length_squared();
                    if sq < d2 {
                        nearest = diff;
                        d2 = sq;
                        at = world;
                    }
                }
            }
            if d2 < remaining * remaining {
                let n = (other.pose.orientation * nearest)
                    .try_normalize()
                    .or_else(|| (self.bounds.at - other.bounds.at).try_normalize())
                    .unwrap_or(V::Z);
                *best = Contact {
                    point: at,
                    n,
                    depth: gap - d2.sqrt(),
                };
            }
        }
    }

    fn terrain(&self, local: Bounds, terrain: &impl Terrain, pitch: f64, best: &mut Contact) {
        if !local.may_block_at(terrain, self.pose, self.bounds) {
            return;
        }
        for block in &self.part.cells {
            let point = self.pose.point(block.center);
            if let Some(hit) = overlap(terrain, point, pitch * 0.5) {
                if hit.depth > best.depth {
                    *best = Contact {
                        point,
                        n: hit.n,
                        depth: hit.depth,
                    };
                }
            }
        }
    }
}

pub(super) struct Joint<'a> {
    pub chain: &'a Chain,
    pub index: usize,
    pub parent: V,
    pub axis: V,
    pub limit: f64,
}

impl Joint<'_> {
    // A compliant terrain correction may separate links. Try instead
    // the closest point on the intersection of the reach sphere with
    // the separating plane. A grazing contact then keeps the original
    // length exactly. An obstructed socket can make this impossible.
    fn on_sphere(&self, pose: Pose, at: V, n: V, pitch: f64) -> Option<Pose> {
        let length = self.chain.links[self.index].1.length();
        let dir = (pose.at - self.parent).try_normalize()?;
        let tangent = dir.reject_from_normalized(n).try_normalize()?;
        let height = (n.dot(at - self.parent) + pitch * 1e-6) / length;
        if height.abs() > 1. {
            return None;
        }
        let next = n * height + tangent * (1. - height * height).sqrt();
        if next.dot(self.axis) < self.limit.cos() || next.dot(dir) < 0.97 {
            return None;
        }
        let mut test = Pose {
            at: self.parent + next * length,
            ..pose
        };
        if self.chain.motion == ChainMotion::ArmSwing {
            test.orientation = (Q::from_rotation_arc(dir, next) * pose.orientation).normalize();
        }
        Some(test)
    }
}

pub(super) struct Solution {
    pub pose: Pose,
    pub deflection: V,
    pub normal: V,
}

pub(super) struct Obstacles<'a> {
    pitch: f64,
    parts: Vec<Solid<'a>>,
    // Enclose the prefix ending just before the immediately preceding
    // link. Most of a long tail points away from all earlier links.
    lo: V,
    hi: V,
}
impl<'a> Obstacles<'a> {
    pub(super) fn new(rig: &'a Rig, bounds: Bounds, body: Pose, links: usize) -> Self {
        let mut parts = Vec::with_capacity(1 + 3 * rig.limbs.len() + links);
        parts.push(Solid::new(&rig.trunk, bounds, body));
        Self {
            pitch: rig.pitch,
            parts,
            lo: V::splat(f64::INFINITY),
            hi: V::splat(f64::NEG_INFINITY),
        }
    }
    fn push(&mut self, solid: Solid<'a>) {
        let previous = self.parts.last().unwrap().bounds;
        self.lo = self.lo.min(previous.at - previous.half);
        self.hi = self.hi.max(previous.at + previous.half);
        self.parts.push(solid);
    }

    pub(super) fn leg(
        &mut self,
        leg: &'a Limb,
        foot: &mut Foot,
        body: Pose,
        yaw: Q,
        terrain: &impl Terrain,
    ) {
        let poses = foot
            .inherited
            .as_deref()
            .copied()
            .unwrap_or_else(|| foot.leg_poses(leg, body, yaw));
        let mut bones = [0, 1, 2].map(|i| Solid::new(&leg.pieces[i], foot.bounds[i], poses[i]));
        let probe = |parts: &[Solid; 3]| {
            let mut hit = Contact::default();
            for (part, local) in parts[..2].iter().zip(foot.bounds) {
                // The foot is resolved by the impulse solver. The hip
                // socket and shared knee intentionally overlap.
                part.contacts(&self.parts[1..], self.pitch, &mut hit);
                part.terrain(local, terrain, self.pitch, &mut hit);
            }
            hit
        };
        let mut hit = probe(&bones);
        // A carried bend can lead into a concave corner as the hip
        // advances. If a centre has entered a solid, compare the ordinary
        // gait solution as well as both local twist directions.
        if hit.depth >= 0.5 * self.pitch && foot.inherited.is_some() && foot.knee_floor.is_none() {
            let ordinary = foot.leg_poses(leg, body, yaw);
            if ordinary[2].orientation.dot(poses[2].orientation).abs() > 1. - 1e-12 {
                let test =
                    [0, 1, 2].map(|i| Solid::new(&leg.pieces[i], foot.bounds[i], ordinary[i]));
                let other = probe(&test);
                if other.depth < hit.depth {
                    bones = test;
                    hit = other;
                    foot.inherited = None;
                }
            }
        }
        if hit.depth > self.pitch * 1e-4 {
            let hip = poses[0].at;
            if let Some(axis) = (foot.at - hip).try_normalize() {
                // The remaining degree of freedom of a two-link leg
                // with both ends fixed is a twist around the hip-ankle
                // axis. Project the witness normal onto that tangent.
                let slope = axis.cross(hit.point - hip).dot(hit.n);
                let step = (hit.depth / slope.abs().max(1e-9))
                    .min(0.14)
                    .copysign(slope);
                for angle in [step, -step] {
                    let mut test = bones;
                    let turn = Q::from_axis_angle(axis, angle);
                    for (i, part) in test[..2].iter_mut().enumerate() {
                        part.pose.at = hip + turn * (part.pose.at - hip);
                        part.pose.orientation = (turn * part.pose.orientation).normalize();
                        part.bounds = foot.bounds[i].world(part.pose);
                    }
                    if probe(&test).depth < hit.depth - 1e-6 * self.pitch {
                        bones = test;
                        let carried = foot.inherited.get_or_insert_with(|| Box::new(poses));
                        **carried = bones.map(|b| b.pose);
                        break;
                    }
                }
            }
        }
        for bone in bones {
            self.push(bone);
        }
    }

    pub(super) fn solve(
        &mut self,
        terrain: &impl Terrain,
        joint: Joint<'a>,
        local: Bounds,
        predicted: Pose,
    ) -> Solution {
        let index = joint.index;
        let chain = joint.chain;
        let (part, rest) = &chain.links[index];
        let mut solid = Solid::new(part, local, predicted);
        let b = solid.bounds;
        // Adjacent links and the shared socket overlap by construction.
        // A short neck may be embedded in the shoulders as well.
        let first = usize::from(index == 0);
        let end = self.parts.len() - usize::from(index > 0);
        let targets = &self.parts[first..end];
        let gaze = chain.motion == ChainMotion::Gaze;
        let outside = index > 0
            && ((b.at - b.half).cmpge(self.hi).any() || (b.at + b.half).cmple(self.lo).any());
        if !gaze && !outside {
            for _ in 0..2 {
                let mut hit = Contact::default();
                solid.contacts(targets, self.pitch, &mut hit);
                if hit.depth < 1e-4 * self.pitch {
                    break;
                }
                let dir = (solid.pose.at - joint.parent)
                    .try_normalize()
                    .unwrap_or(joint.axis);
                let length = rest.length();
                let arm = chain.motion == ChainMotion::ArmSwing;
                let next = if arm {
                    // Following each normal of a ribbed coat can snag a
                    // cuff and cancel the counter-swing. A sideways roll
                    // preserves forward reach.
                    let q = self.parts[0].pose.orientation;
                    let radius = -(hit.point - joint.parent).dot(q * V::Y);
                    let angle = (hit.depth / radius.max(length * 0.2)).min(0.14);
                    Q::from_axis_angle(q * V::X, -chain.socket.z.signum() * angle) * dir
                } else {
                    // A head-on or coincident contact has no unique
                    // tangent. Pick a deterministic side at that limit.
                    let mut tangent = hit.n.reject_from_normalized(dir);
                    if tangent.length_squared() < 1e-12 {
                        tangent = dir.any_orthonormal_vector();
                    }
                    let correction = tangent * hit.depth;
                    (dir + correction.clamp_length_max(0.14 * length) / length).normalize()
                };
                if next.dot(joint.axis) < joint.limit.cos() {
                    break;
                }
                let mut test = solid.pose;
                test.at = joint.parent + next * length;
                if arm {
                    test.orientation =
                        (Q::from_rotation_arc(dir, next) * solid.pose.orientation).normalize();
                }
                if test.at.distance_squared(predicted.at) > (0.22 * length).powi(2) {
                    break;
                }
                solid = Solid::new(part, local, test);
            }
        }
        let deflection = (solid.pose.at - predicted.at).normalize_or_zero();
        let mut normal = V::ZERO;
        if local.may_block_at(terrain, solid.pose, solid.bounds) {
            // A projection for a late voxel can send an earlier one back
            // into an adjacent face. Recheck only after an actual hit.
            let before = solid.pose;
            for _ in 0..if part.cells.len() > 1 { 3 } else { 1 } {
                let mut corrected = false;
                for block in &part.cells {
                    let center = solid.pose.point(block.center);
                    if let Some(hit) = overlap(terrain, center, self.pitch * 0.5) {
                        solid.pose.at += hit.n * hit.depth;
                        corrected |= hit.depth > 1e-7 * self.pitch;
                    }
                }
                if !corrected {
                    break;
                }
            }
            let correction = solid.pose.at - before.at;
            normal = correction.normalize_or_zero();
            solid.bounds.at += correction;
            if !gaze && normal != V::ZERO {
                if let Some(test) = joint.on_sphere(before, solid.pose.at, normal, self.pitch) {
                    // Rotating a broad part to clear one face could put a
                    // different voxel into the ground or another limb.
                    let test = Solid::new(part, local, test);
                    let mut hit = Contact::default();
                    test.terrain(local, terrain, self.pitch, &mut hit);
                    test.contacts(targets, self.pitch, &mut hit);
                    if hit.depth < 1e-6 * self.pitch {
                        solid = test;
                    }
                }
            }
        }
        self.push(solid);
        Solution {
            pose: solid.pose,
            deflection,
            normal,
        }
    }
}

#[cfg(test)]
mod tests;
