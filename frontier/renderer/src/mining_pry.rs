//! Experimental second grip motion after the point seats against a cracked
//! stone face. The same fracture and tool bonds account for the extra work.

use super::*;
use std::sync::OnceLock;

const TORQUE_NM: f32 = 60.;
const GRIP_ANGLE: f32 = 0.15;
const SWEEP_SLICES: u32 = 6;

pub(super) fn enabled() -> bool {
    static ACTIVE: OnceLock<bool> = OnceLock::new();
    crate::physics::enabled()
        && *ACTIVE.get_or_init(|| std::env::var_os("FRONTIER_PICK_PRY").is_some_and(|v| v == "1"))
}

fn budget(angle: f32) -> f32 {
    TORQUE_NM * angle.clamp(0., GRIP_ANGLE)
}

fn sweep(
    stroke: &mut Stroke,
    pick: &Pick,
    world: &World,
    hit: &Contact,
    axis: Vec3,
) -> (Pose, f32) {
    let saved = stroke.motion;
    let pivot = hit.point;
    let initial = saved.start;
    let pose = |angle| {
        let rotation = Quat::from_axis_angle(axis, angle);
        Pose {
            position: pivot + rotation * (initial.position - pivot),
            rotation: (rotation * initial.rotation).normalize(),
        }
    };
    let increment = GRIP_ANGLE / SWEEP_SLICES as f32;
    let mut travelled = 0.;
    for _ in 0..SWEEP_SLICES {
        let start = pose(travelled);
        let end = pose(travelled + increment);
        stroke.motion = Motion {
            start,
            linear: end.position - start.position,
            angular: axis * increment,
        };
        // The one seated tip/stone pair defines the fulcrum. Every other
        // voxel can stop the grip, including the rest of the head on stone.
        if let Some(blocked) = stroke.collide_except(pick, world, 1., Some((hit.moving, hit.cell)))
        {
            travelled += increment * blocked.time.max(0.);
            break;
        }
        travelled += increment;
    }
    stroke.motion = saved;
    (pose(travelled), travelled)
}

impl Mining {
    pub(super) fn try_pry(
        &mut self,
        world: &mut World,
        stroke: &mut Stroke,
        hit: &Contact,
        incoming: Vec3,
    ) -> bool {
        if hit.body.is_some()
            || stroke.power < 2.95
            || -incoming.dot(hit.normal) < 0.45 * incoming.length()
        {
            return false;
        }
        self.ledger.pry_attempts += 1;
        let Some(pick) = self.pick.as_ref() else {
            return false;
        };
        // The beveled point often meets the face on the preceding row
        // of the taper. The collar, handle and rear blade never seat.
        if !pick.lattice.voxels[hit.moving].is_some_and(|v| v.cell.z >= PICK_POINT_Z - 1) {
            return false;
        }
        self.ledger.pry_tip_contacts += 1;
        if world.material_without_fluid(hit.cell) != Material::Stone {
            return false;
        }
        let mut gaps = Vec::new();
        let mut supports = Vec::new();
        for direction in DIRECTIONS {
            let side = direction.as_vec3();
            if side.dot(hit.normal).abs() > 0.25 {
                continue;
            }
            let neighbor = offset(hit.cell, direction);
            if world.material(neighbor) == Material::Air {
                gaps.push(side);
            } else if world.material_without_fluid(neighbor) == Material::Stone {
                // A normal strike may detach the original chip and the
                // next tip contact may be a fresh corner beside the new
                // void. Require the neighboring stone that makes that
                // real shoulder a usable fulcrum, even without a stored
                // broken bond through the newly exposed cell.
                let ends = if direction.element_sum() < 0 {
                    [neighbor, hit.cell]
                } else {
                    [hit.cell, neighbor]
                };
                if self.broken_faces.get(&ends) != Some(&[Material::Stone; 2]) {
                    supports.push(side);
                }
            }
        }
        if gaps.is_empty() || supports.is_empty() {
            return false;
        }
        self.ledger.pry_seated += 1;
        let origin = center(stroke.anchor);
        let pivot = origin + hit.point.as_dvec3();
        if !self.contacts.near(&self.detached, pivot, 1.2).is_empty() {
            return false;
        }
        let point = (pivot - center(hit.cell)).as_vec3();
        let edge = voxel_size() as f32;
        let mut best = None;
        for side in gaps {
            let Some(backing) = supports.iter().find(|backing| backing.dot(side) < -0.5) else {
                continue;
            };
            // Pivot the tip contact toward the free gap. The opposite
            // supported side carries the reaction through the corner.
            let axis = side.cross(hit.normal).normalize_or_zero();
            let (pose, angle) = sweep(stroke, pick, world, hit, axis);
            let contact_arm = (edge * 0.5 - point.dot(*backing)).max(edge * 0.2);
            if best.is_none_or(|(old, _, _, _)| angle > old) {
                best = Some((angle, pose, side, contact_arm));
            }
        }
        let Some((angle, pose, side, contact_arm)) = best else {
            return false;
        };
        let input = budget(angle);
        if input < 0.05 {
            return false;
        }
        self.ledger.pry_sweeps += 1;
        let force = (hit.normal + side).normalize() * (TORQUE_NM / contact_arm);
        let mut work = input;
        let mined = self.mined;
        self.break_terrain(
            world,
            hit.cell,
            point,
            force * IMPACT_DURATION,
            hit.normal,
            &mut work,
        );
        let pick = self.pick.as_mut().unwrap();
        let tool_budget = work;
        let reaction = if world.blocking_material(hit.cell).is_blocking() {
            force
        } else {
            force * ((input - work) / input).clamp(0., 1.)
        };
        let outcome = pick.lattice.fracture_tool(
            hit.moving,
            pose.rotation.conjugate() * (hit.point - pose.position),
            pose.rotation.conjugate() * -reaction,
            &mut work,
        );
        self.ledger.tool_faces += u64::from(outcome.faces);
        self.ledger.tool_bonds_j += f64::from(tool_budget - work);
        self.ledger.tool_cells += outcome.loose.iter().map(|v| v.len() as u64).sum::<u64>();
        if !outcome.loose.is_empty() {
            let grip = origin + pose.position.as_dvec3();
            self.fractures
                .extend(outcome.loose.into_iter().map(|voxels| {
                    Loose::new(voxels, grip, pose.rotation, Vec3::ZERO, Vec3::ZERO, EDGE)
                }));
            pick.refresh_inertia();
        }
        if work == input {
            // A freely returning elastic load left no fracture or motion.
            // Keep normal follow-through and avoid adding any net work.
            return false;
        }
        self.ledger.finish_pry(input, work);
        self.ledger.pry_terrain_cells += self.mined - mined;
        stroke.grip_released = true;
        stroke.motion.start = pose;
        stroke.motion.linear = Vec3::ZERO;
        stroke.motion.angular = Vec3::ZERO;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pry_budget_tracks_swept_angle_and_stays_bounded() {
        assert_eq!(budget(0.), 0.);
        assert!((budget(GRIP_ANGLE * 0.5) - 4.5).abs() < 1e-6);
        assert!((budget(10.) - 9.).abs() < 1e-6);
    }
}
