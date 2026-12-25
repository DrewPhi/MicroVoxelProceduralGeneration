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
    /// The rigid jet transfers to the wreckage solver when its hull enters
    /// water. A dry excavation can lie below sea level and a stream above it.
    pub(super) fn jet_water_entry(
        &mut self, world: &World, surface: Option<&Surface>, from: Camera, to: Camera,
    ) -> Option<f64> {
        self.wet_sweep(Water { world, surface }, from, axes(from), to.position, axes(to))?
            .first().map(|hit| hit.fraction)
    }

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
        let loading = self.dynamics.loading;
        let omega = self.dynamics.angular_velocity;
        // Predict one load step around the actual mass centre. Do not
        // integrate dynamics twice or mutate the surface before sampling.
        let next = frame * Mat3::from_quat(Quat::from_scaled_axis(omega * STEP));
        let end = start + (speed * STEP + (frame - next) * loading.center).as_dvec3();
        let water = Water { world, surface: surface.as_deref() };
        let Some(sweep) = self.wet_sweep(water, pose, frame, end, next) else { return };
        let kind = self.kind();
        let asset = asset_for(kind);
        let joints = &sweep.joints;
        let attached = self.attached();
        let flex = self.dynamics.wing_flex;
        let stations = |i: usize| {
            let cells = &asset.cells[i];
            let n = cells.len().min(6);
            (0..n).map(move |j| {
                let (part, cell, _) = cells[(2 * j + 1) * cells.len() / (2 * n)];
                let rest = (cell.as_vec3() + 0.5) * aircraft_damage::EDGE;
                let station = joints[part as usize].transform_point3(rest);
                if (1..17).contains(&i) {
                    aircraft_damage::flex_point(kind, station, rest.x, flex)
                } else {
                    station
                }
            })
        };
        let local = frame.transpose();
        #[cfg(test)]
        let dry = *total;
        let mut drag = Forces::default();
        let mut nodes = [Forces::default(); COUNT];
        let mut reactions = [Reaction::default(); 3];
        let mut current = Vec3::ZERO;
        let mut weight = 0.;
        let gravity = local * Vec3::Y * physics::GRAVITY;
        let mut apply = |i: usize, station: Vec3, p: DVec3, volume: f32, area: f32| {
            let Some(liquid) = water.liquid(p) else { return false };
            let arm = station - loading.center;
            let velocity = speed + frame * omega.cross(arm);
            let share = liquid.fraction(edge as f32);
            let lift = gravity * (liquid.density * volume * share);
            total.apply(lift, arm);
            let lever = station - asset.structure[i].center;
            self.wet_nodes[i].apply(lift, lever);
            let f = local * liquid.drag(velocity, area * share, 0.9);
            nodes[i].apply(f, lever);
            drag.apply(f, arm);
            let w = f.length();
            let band = if station.x < -1. { 0 } else if station.x > 1. { 2 } else { 1 };
            reactions[band].add(local * (p - start).as_vec3(), f);
            current += liquid.velocity * w;
            weight += w;
            true
        };
        let mut sampled = false;
        for i in 0..COUNT {
            if !live(attached, i) { continue; }
            let samples = stations(i);
            let n = samples.len();
            if n == 0 { continue; }
            let share = asset.cells[i].len() as f32 / n as f32;
            let cell_volume = share * aircraft_damage::EDGE.powi(3);
            let area = (cell_volume * n as f32).powf(2. / 3.) / n as f32;
            for station in samples {
                let p = start + (frame * station).as_dvec3();
                sampled |= apply(i, station, p, cell_volume, area);
            }
        }
        // A single wet voxel between stations or endpoints must not load a
        // whole wing. Use one native contact for its fraction of the tick.
        if !sampled {
            if let Some(hit) = sweep.first() {
                let p = DVec3::from_array(hit.cell.center_m());
                let edge = aircraft_damage::EDGE.min(edge as f32);
                apply(hit.node, hit.local, p, hit.duration * edge.powi(3), hit.duration * edge.powi(2));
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
    use crate::aircraft_model::{structural_cells, Part};
    use frontier_world::{Cell, Material};

    fn leading_edge() -> DVec3 {
        // A wing station strictly between the seven old rigid probes.
        let tip = structural_cells(ModelKind::Sr71)[Part::Body as usize]
            .keys().filter(|c| c.x == 32 && c.y == 0).max_by_key(|c| c.z).unwrap();
        ((tip.as_vec3() + 0.5) * aircraft_damage::EDGE).as_dvec3()
    }

    #[test]
    fn highlands_clearance_dry_route_never_enters_native_water_traversal() {
        let mut world = World::highlands(120);
        let surface = Surface::default();
        let pose = Camera {
            position: DVec3::new(-125., 2800., -80.),
            yaw: 0., pitch: 0., roll: 0., ..Camera::fixture()
        };
        let c = Cell::from_meters(pose.position.to_array());
        world.set_fluid_occupancy((0..512).map(|z| (Cell { y: 20, z: c.z + z, ..c }, true)));
        let water = Water { world: &world, surface: Some(&surface) };
        for kind in [ModelKind::Skyhawk, ModelKind::Scout, ModelKind::Da62, ModelKind::Sr71] {
            let mut plane = Aircraft { dynamics: Dynamics::for_kind(kind), ..Default::default() };
            let end = pose.position + DVec3::Z * 8.;
            assert!(plane.wet_sweep(water, pose, Mat3::IDENTITY, end, Mat3::IDENTITY).is_none());
        }
    }

    #[test]
    fn highlands_clearance_jet_crosses_dry_datum_and_sweeps_one_wet_voxel() {
        let mut jet = Aircraft {
            dynamics: Dynamics::for_kind(ModelKind::Sr71),
            gear: 1., gear_up: true, ..Default::default()
        };
        let mut dry = Camera {
            position: DVec3::new(-1100., -14., -2077.),
            yaw: 0., pitch: 0., roll: 0., ..Camera::fixture()
        };
        jet.dynamics.velocity = Vec3::Z * 480.;
        assert!(jet.step(&mut dry, &World::empty(2), FlightInput::default(), |_| Vec3::ZERO));
        assert!(dry.position.y < 0.);
        let mut world = World::highlands(93);
        let cell = Cell { x: -12007, y: 80000, z: -4095 };
        let target = DVec3::from_array(cell.center_m());
        let from = Camera {
            position: target - leading_edge() - DVec3::Z * 2.,
            yaw: 0., pitch: 0., roll: 0., ..dry
        };
        let to = Camera { position: from.position + DVec3::Z * 4., ..from };
        let mut sweep = |w: &World| jet.jet_water_entry(w, None, from, to);
        assert_eq!(sweep(&world), None);
        world.set(cell, Material::Water);
        let expected = (2. - 0.5 * (voxel_size() + f64::from(aircraft_damage::EDGE))) / 4.;
        assert!((sweep(&world).unwrap() - expected).abs() < 1e-6);
        world.set_fluid_occupancy([(cell, false)]);
        assert_eq!(sweep(&world), None);
        world.set_fluid_occupancy([(cell, true)]);
        let mut wet = from;
        jet.dynamics = Dynamics::for_kind(ModelKind::Sr71);
        jet.dynamics.velocity = Vec3::Z * 480.;
        assert!(!jet.step(&mut wet, &world, FlightInput::default(), |_| Vec3::ZERO));
        assert!(wet.position.z > from.position.z && wet.position.z < to.position.z);
        assert!(jet.damage.is_none(), "water cannot create an excavation impulse");
    }

    #[test]
    fn highlands_clearance_only_published_spray_can_reach_the_airborne_jet() {
        let mut jet = Aircraft {
            dynamics: Dynamics::for_kind(ModelKind::Sr71),
            gear: 1., gear_up: true, ..Default::default()
        };
        let mut world = World::highlands(381);
        let lip = Cell { x: -321, y: 80000, z: -147 };
        world.highlands_spring = Some([lip, lip, Cell { y: lip.y - 124, ..lip }]);
        let mut surface = Surface::default();
        surface.stream.advance(&mut world, 0.);
        let c = *surface.stream.cells.iter().min_by_key(|p| p.y).unwrap();
        // Publish, then turn off the inlet. Occupancy persists until
        // the stream's next publication, independent of the edit map.
        world.set_fluid_occupancy((-5..=5).map(|x| (Cell { x: lip.x + x, ..lip }, false)));
        let pose = Camera {
            position: DVec3::from_array(c.center_m()) - leading_edge(),
            yaw: 0., pitch: 0., roll: 0., ..Camera::fixture()
        };
        assert!(!world.contains_water(c));
        assert_eq!(jet.jet_water_entry(&world, None, pose, pose), None);
        assert_eq!(jet.jet_water_entry(&world, Some(&surface), pose, pose), Some(0.));
        world.highlands_spring = None;
        surface.stream.advance(&mut world, 0.);
        assert_eq!(jet.jet_water_entry(&world, Some(&surface), pose, pose), None);
    }

    #[test]
    fn highlands_clearance_flexed_twin_wing_crosses_water_between_load_samples() {
        if !physics::enabled() { return; }
        let mut plane = Aircraft {
            dynamics: Dynamics::for_kind(ModelKind::Da62), ..Default::default()
        };
        plane.enable_damage();
        plane.dynamics.wing_flex = [0.58, -0.05];
        let cell = asset_for(plane.kind()).cells[8].iter()
            .filter(|(part, _, _)| *part == Part::Body)
            .map(|(_, c, _)| *c).max_by_key(|c| (c.x, c.y, c.z)).unwrap();
        let rest = (cell.as_vec3() + 0.5) * aircraft_damage::EDGE;
        let local = aircraft_damage::flex_point(plane.kind(), rest, rest.x, plane.dynamics.wing_flex);
        let wet = Cell { x: -3_500_001, y: 80000, z: -2_560_004 };
        let mut world = World::highlands(41);
        let pose = Camera {
            position: DVec3::from_array(wet.center_m()) - local.as_dvec3() + DVec3::Y * 0.5,
            yaw: 0., pitch: 0., roll: 0., ..Camera::fixture()
        };
        plane.dynamics.velocity = Vec3::NEG_Y / STEP;
        world.set_fluid_occupancy([(wet, true)]);
        let mut turning = pose;
        turning.position.y -= 0.5;
        let water = Water { world: &world, surface: None };
        for roll in [0.35, -0.35] {
            let route = plane.wet_sweep(water, turning, Mat3::from_rotation_z(roll),
                turning.position, Mat3::from_rotation_z(-roll)).unwrap();
            let hit = route.first().unwrap();
            assert_eq!((hit.node, hit.cell), (8, wet));
            assert!((0.3..0.7).contains(&hit.fraction));
        }
        let loads = |plane: &mut Aircraft| {
            let mut result = Forces::default();
            plane.water_loads(&world, None, pose, Mat3::IDENTITY, &mut result);
            result
        };
        let entry = loads(&mut plane);
        assert!(entry.force.y > 0. && entry.moment.z.abs() > 0.);
        assert!(plane.wet_nodes[8].force.y > 0.);
        plane.dynamics.attached &= !(1 << 8);
        assert_eq!(loads(&mut plane).force, Vec3::ZERO);
    }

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
    fn highlands_clearance_observes_wet_edits_at_posed_stations() {
        if !physics::enabled() {
            return;
        }
        let mut world = World::highlands(93);
        let mut camera = Camera {
            position: DVec3::new(-64.03125, 5000.03125, -16.03125),
            ..Camera::fixture()
        };
        let kind = ModelKind::Da62;
        let mut plane = Aircraft::enter_as(&world, &mut camera, kind);
        plane.enable_damage();
        plane.dynamics.velocity = Vec3::ZERO;
        // Exaggerate flex to place just one wet station outside the old
        // fixed nine-metre aircraft radius.
        let flex = [20.; 2];
        plane.dynamics.wing_flex = flex;
        let cells = &asset_for(kind).cells[8];
        let (part, cell, _) = cells[cells.len() / (2 * cells.len().min(6))];
        let rest = (cell.as_vec3() + 0.5) * aircraft_damage::EDGE;
        let joints = aircraft_damage::pose_joints(plane.presentation(camera));
        let moved = joints[part as usize].transform_point3(rest);
        let offset = aircraft_damage::flex_point(kind, moved, rest.x, flex);
        assert!(offset.y > 10.);
        let wet = Cell::from_meters((camera.position + offset.as_dvec3()).to_array());
        world.set_fluid_occupancy([(wet, true)]);
        let mut loads = Forces::default();
        plane.water_loads(&world, None, camera, Mat3::IDENTITY, &mut loads);
        assert!(loads.force.y > 0.);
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
