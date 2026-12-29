//! Walking contacts with native chips. The walking hull remains kinematic.
//! Its attempted motion supplies a limited impulse to nearby fragments.
//! The old occupancy blocks the walk until the real chip actually moves.
use super::*;

const MAX_PUSHES: usize = 32;
const MAX_FORCE: f32 = 460.;
const MAX_POWER: f32 = 240.;

#[derive(Default)]
pub(super) struct Foot {
    pub(super) cells: HashMap<Cell, Material>,
    candidates: Vec<usize>,
    pub(super) impulses: u64,
    pub(super) supplied_j: f64,
}

impl Mining {
    pub(crate) fn walking_material(&self, cell: Cell) -> Option<Material> {
        self.settled_material(cell)
            .or_else(|| self.rotor_material(cell))
            .or_else(|| self.foot.cells.get(&cell).copied())
    }

    // The walker tests the current pose only. Stair and clearance probes
    // must never apply impulses or wake a rigid body.
    pub(crate) fn walking_query(&self) -> impl FnMut(Cell) -> Option<Material> + '_ {
        let mut active = if crate::physics::enabled() {
            self.contacts.active_walk(&self.detached)
        } else {
            None
        };
        move |cell| self.walking_material(cell)
            .or_else(|| active.as_mut().and_then(|sample| sample(cell)))
    }

    pub(crate) fn prepare_foot_contact(
        &mut self,
        eye: DVec3,
        velocity: [f64; 2],
        dt: f32,
        crouch: f64,
    ) {
        let foot = &mut self.foot;
        foot.cells.clear();
        if self.fractures.is_empty()
            || !crate::physics::enabled()
            || !eye.is_finite()
            || !dt.is_finite()
            || !velocity.iter().all(|v| v.is_finite())
        {
            return;
        }
        let feet = eye - DVec3::Y * crate::walking::EYE_HEIGHT;
        let dt = dt.clamp(0., 0.1);
        let velocity = crate::walking::stride(velocity, crouch);
        let drive = Vec3::new(velocity[0] as f32, 0., velocity[1] as f32).clamp_length_max(6.);
        let speed = drive.length();
        let forward = drive.normalize_or_zero();
        let side = Vec3::Y.cross(forward);
        // The full native walking sweep, including step up and a jump.
        let moving = velocity[0].abs().max(velocity[1].abs()).min(15.) * f64::from(dt);
        let range = DVec3::new(0.40 + moving, 2., 0.40 + moving);
        let origin = feet + DVec3::Y * 0.75;
        self.debris
            .near_walk(origin, range, self.fractures.len(), &mut foot.candidates);
        let mut impulse_budget = MAX_FORCE * dt;
        let mut work_budget = MAX_POWER * dt;
        let mut pushes = 0;
        for &index in &foot.candidates {
            let chip = &mut self.fractures[index];
            let pose = chip.body.pose;
            let radius = f64::from(chip.body.shape.size.length());
            if (pose.center - origin).abs().cmpgt(range + radius).any() {
                continue;
            }
            let mut hit = None;
            for (index, voxel) in chip.voxels.iter().enumerate() {
                let arm = pose.orientation * (voxel.cell.as_vec3() * chip.edge - chip.local_center);
                let cell = Cell::from_meters((pose.center + arm.as_dvec3()).to_array());
                // Several rotated centres can quantize to one walking
                // cell. Keep the first occurrence in stable candidate order.
                let material = chip
                    .materials
                    .as_ref()
                    .map_or(Material::Stone, |m| m[index]);
                foot.cells.entry(cell).or_insert(material);
                if speed < 0.01 || pushes >= MAX_PUSHES || impulse_budget <= 0. || work_budget <= 0.
                {
                    continue;
                }
                // Use exactly the same cell bounds as the walker. Avoid a
                // kick to the floor underneath the stance foot. Driving a
                // support upward can wedge the walker under a low roof.
                let d = (center(cell) - feet).as_vec3();
                let height = voxel_size() as f32 * 0.5;
                if d.y <= -height + 1e-5
                    || d.y >= 1.75 - crouch as f32 + height
                    || d.dot(forward) < 0.
                {
                    continue;
                }
                let end = d - drive * dt;
                let reach = 0.225 + height + 0.0001;
                let excess = (d.abs() - reach).max(Vec3::ZERO);
                let closeness = excess.x + excess.z;
                if d.x.min(end.x) > reach
                    || d.x.max(end.x) < -reach
                    || d.z.min(end.z) > reach
                    || d.z.max(end.z) < -reach
                {
                    continue;
                }
                if hit.is_none_or(|(score, _, _)| closeness < score) {
                    hit = Some((closeness, d, arm));
                }
            }
            let Some((_, d, arm)) = hit else { continue };
            // The boot's rounded toe deflects a chip toward the nearer side.
            let lateral = (d.dot(side) / 0.12).clamp(-1., 1.);
            let axis = (forward + side * lateral + Vec3::Y * 0.32).normalize();
            let body = &mut chip.body;
            let v = (body.velocity + body.angular.cross(arm)).dot(axis);
            let closing = drive.dot(axis) - v;
            if closing <= 0. {
                continue;
            }
            let torque = arm.cross(axis);
            let spin = pose.orientation
                * (body.shape.inverse_inertia * (pose.orientation.conjugate() * torque));
            let inverse = body.shape.mass.recip() + torque.dot(spin);
            // Solve J*v + J²*inverse/2 <= available work, retaining
            // the rotational contribution of an eccentric kick.
            let max_j = ((v * v + 2. * work_budget * inverse).sqrt() - v) / inverse;
            let j = (closing / inverse).min(impulse_budget).min(max_j);
            if !(j > 0.) {
                continue;
            }
            let spent = (j * (v + 0.5 * j * inverse)).max(0.);
            body.velocity += axis * (j / body.shape.mass);
            body.angular += spin * j;
            impulse_budget -= j;
            work_budget -= spent;
            pushes += 1;
            foot.impulses += 1;
            foot.supplied_j += f64::from(spent);
            self.debris.wake_one(&mut self.fractures, index);
        }
    }
}
