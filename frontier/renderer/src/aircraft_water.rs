//! Water loads at attached native airframe stations. Use the same mask as
//! structural damage. Detached parts leave the integration immediately.
use super::*;
use crate::{
    medium::Water,
    physics::{self, liquid::dissipative_scale},
    voxel_waves::Surface,
};
use aircraft_damage::{asset_for, live, COUNT};

// Preserve separated contact locations. A single force centroid can land
// on a dry fuselage between wet wings and erase both reactions.
#[derive(Default, Clone, Copy)]
struct Reaction {
    first: Vec3,
    force: Vec3,
    weight: f32,
}

impl Reaction {
    fn add(&mut self, station: Vec3, f: Vec3) {
        let weight = f.length();
        self.first += station * weight;
        self.force += f;
        self.weight += weight;
    }

    fn resolve(self, frame: Mat3, dt: f32) -> Option<(Vec3, Vec3)> {
        if self.weight <= 0. { return None; }
        Some((frame * (self.first / self.weight), -(frame * self.force) * dt))
    }
}

impl Aircraft {
    pub(super) fn water_loads(
        &mut self,
        world: &World,
        mut surface: Option<&mut Surface>,
        pose: Camera,
        frame: Mat3,
        total: &mut Forces,
    ) {
        self.wet_nodes.fill(Forces::default());
        if !physics::enabled() {
            return;
        }
        let edge = voxel_size();
        let start = pose.position;
        let speed = self.dynamics.velocity;
        let end = start + (speed * STEP).as_dvec3();
        let radius = 9.;
        let no_edits = world.terrain_edits().len() == 0 && world.fluid_edits().len() == 0;
        if no_edits && world.fbm_terrain().is_none() {
            return;
        }
        if no_edits
            && start.y.min(end.y) > radius + 8.
            && self
                .damage
                .as_mut()
                .is_some_and(|d| d.clearance.sky(world, start, end, radius))
        {
            return;
        }
        let water = Water {
            world,
            surface: surface.as_deref(),
        };
        let local = frame.transpose();
        let loading = self.dynamics.loading;
        let omega = self.dynamics.angular_velocity;
        #[cfg(test)]
        let dry = *total;
        let mut drag = Forces::default();
        let mut nodes = [Forces::default(); COUNT];
        let mut reactions = [Reaction::default(); 3];
        let mut current = Vec3::ZERO;
        let mut weight = 0.;
        let asset = asset_for(self.kind());
        let gravity = local * Vec3::Y * physics::GRAVITY;
        // Sample the same posed native cells that render and detach. A
        // retracted undercarriage should not plough through the water.
        let joints = aircraft_damage::pose_joints(self.presentation(pose));
        let attached = self.attached();
        for (i, node) in asset.structure.iter().enumerate() {
            if !live(attached, i) {
                continue;
            }
            let count = asset.cells[i].len();
            let n = count.min(6);
            if n == 0 {
                continue;
            }
            let share = count as f32 / n as f32;
            let cell_volume = share * aircraft_damage::EDGE.powi(3);
            // Match a compact solid's projected area. The individual
            // positions and lever arms come from unmerged native cells.
            let area = (cell_volume * n as f32).powf(2. / 3.) / n as f32;
            for j in 0..n {
                let (part, cell, _) = asset.cells[i][(2 * j + 1) * count / (2 * n)];
                let rest = (cell.as_vec3() + 0.5) * aircraft_damage::EDGE;
                let mut station = joints[part as usize].transform_point3(rest);
                if (1..17).contains(&i) {
                    station = aircraft_damage::flex_point(
                        self.kind(),
                        station,
                        rest.x,
                        self.dynamics.wing_flex,
                    );
                }
                let arm = station - loading.center;
                let velocity = speed + frame * omega.cross(arm);
                let p = start + (frame * station).as_dvec3();
                let Some(liquid) = water.liquid(p) else {
                    continue;
                };
                let share = liquid.fraction(edge as f32);
                let lift = gravity * (liquid.density * cell_volume * share);
                total.apply(lift, arm);
                self.wet_nodes[i].apply(lift, station - node.center);
                let f = local * liquid.drag(velocity, area * share, 0.9);
                nodes[i].apply(f, station - node.center);
                drag.apply(f, arm);
                let w = f.length();
                let band = if station.x < -1. { 0 } else if station.x > 1. { 2 } else { 1 };
                reactions[band].add(station, f);
                current += liquid.velocity * w;
                weight += w;
            }
        }
        if weight <= 0. {
            #[cfg(test)]
            self.check_water_resultant(dry, *total);
            return;
        }
        let scale = dissipative_scale(
            drag,
            STEP,
            loading.mass,
            loading.inverse_inertia(),
            local * (speed - current / weight),
            omega,
        );
        total.force += drag.force * scale;
        total.moment += drag.moment * scale;
        for (load, d) in self.wet_nodes.iter_mut().zip(nodes) {
            load.force += d.force * scale;
            load.moment += d.moment * scale;
        }
        #[cfg(test)]
        self.check_water_resultant(dry, *total);
        if let Some(s) = surface.as_mut() {
            for reaction in reactions {
                let Some((offset, impulse)) = reaction.resolve(frame, scale * STEP) else { continue };
                let p = start + offset.as_dvec3();
                if let Some(head) = crate::play_water::surface(world, p, p.y) {
                    s.push(world, p, head, impulse, 0.45);
                }
            }
        }
    }

    // Structural loads use a different origin for every station. Move each
    // wrench back to the flight CG before checking it against the force and
    // moment actually applied. Normalize by the terms before cancellation.
    #[cfg(test)]
    fn check_water_resultant(&self, dry: Forces, total: Forces) {
        let asset = asset_for(self.kind());
        let mut sum = dry;
        let mut f = dry.force.length();
        let mut m = dry.moment.length();
        for (i, load) in self.wet_nodes.iter().enumerate() {
            if !live(self.attached(), i) {
                assert_eq!((load.force, load.moment), (Vec3::ZERO, Vec3::ZERO));
            }
            let arm = asset.structure[i].center - self.dynamics.loading.center;
            sum.apply(load.force, arm);
            sum.moment += load.moment;
            f += load.force.length();
            m += load.moment.length() + arm.cross(load.force).length();
        }
        assert!(
            total.force.distance(sum.force) <= 0.001 + f * 1e-5,
            "water resultant {total:?} vs stations {sum:?}"
        );
        assert!(
            total.moment.distance(sum.moment) <= 0.001 + m * 1e-5,
            "water moment {total:?} vs stations {sum:?}"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frontier_world::Cell;
    #[test]
    fn separated_wing_reactions_return_scaled_drag_and_roll_moment() {
        let frame = Mat3::from_rotation_z(0.19);
        let dt = STEP * 0.4;
        let mut sum = Forces::default();
        let mut reaction = Forces::default();
        for x in [-4., 4.] {
            let station = Vec3::X * x;
            let force = Vec3::Y * (15. + x);
            sum.apply(frame * force * dt, frame * station);
            let mut region = Reaction::default();
            region.add(station, force);
            let (arm, impulse) = region.resolve(frame, dt).unwrap();
            reaction.apply(impulse, arm);
        }
        assert!(sum.moment.length() > 0.);
        assert!((sum.force + reaction.force).length() < 1e-6);
        assert!((sum.moment + reaction.moment).length() < 1e-6);
    }

    #[test]
    fn water_only_loads_attached_wet_voxels() {
        if !physics::enabled() {
            return;
        }
        let (mut world, mut camera) = super::super::tests::runway();
        camera.position.y += 100.;
        let mut plane = Aircraft::enter_as(&world, &mut camera, ModelKind::Da62);
        plane.enable_damage();
        plane.dynamics.velocity = Vec3::NEG_Y * 6.;
        let mut dry = Forces::default();
        plane.water_loads(&world, None, camera, Mat3::IDENTITY, &mut dry);
        assert_eq!(dry.force, Vec3::ZERO);
        let asset = asset_for(plane.kind());
        let wing = 4;
        let wet = asset.cells[wing].iter().map(|(_, c, _)| {
            let p = camera.position + ((c.as_vec3() + 0.5) * aircraft_damage::EDGE).as_dvec3();
            (Cell::from_meters(p.to_array()), true)
        });
        world.set_fluid_occupancy(wet);
        let mut loads = Forces::default();
        plane.water_loads(&world, None, camera, Mat3::IDENTITY, &mut loads);
        assert!(loads.force.y > 0. && loads.moment.z.abs() > 0.);
        assert!(plane.wet_nodes[wing].force.y > 0.);
        plane.dynamics.attached &= !(1 << wing);
        let mut removed = Forces::default();
        plane.water_loads(&world, None, camera, Mat3::IDENTITY, &mut removed);
        assert_eq!(plane.wet_nodes[wing].force, Vec3::ZERO);
        assert!(removed.force.y < loads.force.y);
    }
}

#[cfg(test)]
#[path = "aircraft_river.rs"]
mod river;
