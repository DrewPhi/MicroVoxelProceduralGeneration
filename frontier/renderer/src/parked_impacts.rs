//! Piloted and parked aircraft meet moving and settled voxel assemblies
//! through the same station mask and transformed cells as detached parts.
use super::*;
use crate::{
    aircraft_damage as damage,
    falling_body::{contacts::SettledBodies, sweep, FallingBody},
    physics::contact::graph::{Constraint, Edge, Graph, Node},
};
use destruction::Pose;
use frontier_runtime::structure::Load;

#[path = "parked_contact_bounds.rs"]
mod bounds;

/// Transient scene counters survive the loss of a parked aircraft. Only
/// resolved contacts with detached native geometry contribute. Measure
/// both stored velocity changes before any airframe components separate.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RubbleContacts {
    pub contacts: usize,
    pub two_way_groups: usize,
    pub impulse_ns: f64,
    pub peak_ns: f64,
    pub normal_loss_j: f64,
    pub damage_j: f64,
    pub aircraft_ns: DVec3,
    pub rubble_ns: DVec3,
    strongest: [DVec3; 2],
}

impl RubbleContacts {
    fn exchange(&mut self, aircraft: DVec3, rubble: DVec3) {
        self.aircraft_ns += aircraft;
        self.rubble_ns += rubble;
        if aircraft.dot(rubble) < 0. {
            self.two_way_groups += 1;
            if aircraft.length_squared() > self.strongest[0].length_squared() {
                self.strongest = [aircraft, rubble];
            }
        }
    }

    pub(crate) fn json(&self) -> serde_json::Value {
        let [plane, rubble] = self.strongest;
        serde_json::json!({
            "contacts": self.contacts,
            "two_way_groups": self.two_way_groups,
            "impulse_ns": self.impulse_ns,
            "peak_ns": self.peak_ns,
            "normal_loss_j": self.normal_loss_j,
            "damage_j": self.damage_j,
            "aircraft_ns": self.aircraft_ns.to_array(),
            "rubble_ns": self.rubble_ns.to_array(),
            "strongest_aircraft_ns": plane.to_array(),
            "strongest_rubble_ns": rubble.to_array(),
            "strongest_residual": (plane + rubble).length() / (plane.length() + rubble.length()).max(1.),
        })
    }
}

/// Once struck or undermined, use unpiloted flight, brakes and gear loads until
/// parked again. Velocity and angular velocity are already checkpointed.
pub(crate) fn advance_parked(
    parked: &mut Option<(Aircraft, Camera)>,
    world: &mut World,
    scene: &mut destruction::Scene,
    dt: f32,
    air: Air<'_>,
    water: Option<&mut crate::voxel_waves::Surface>,
) {
    let Some((plane, pose)) = parked else { return };
    if dt <= 0. {
        return;
    }
    if plane.grounded
        && plane.dynamics.velocity == Vec3::ZERO
        && plane.dynamics.angular_velocity == Vec3::ZERO
    {
        let frame = axes(*pose);
        if !plane.parked_support.as_ref().is_some_and(|s| world.matches_solid_snapshot(s)) {
            // Use the flight solver's rounded tread samples on edited floors.
            let gear = plane.gear_loads(world, *pose, frame, &mut Forces::default());
            plane.parked_support = gear.forces.iter().all(|f| f.length_squared() > 0.)
                .then(|| world.solid_snapshot());
            if plane.parked_support.is_some() {
                plane.gear_compression = gear.compression;
            }
        }
        if plane.parked_support.is_some() {
            // Floods, stream publication and wave crests do not change
            // the solid snapshot. Only a dry, supported hull can sleep.
            let liquid = crate::medium::Water { world, surface: water.as_deref() };
            if plane.wet_sweep(liquid, *pose, frame, pose.position, frame)
                .is_none_or(|s| s.first().is_none())
            {
                return;
            }
            plane.parked_support = None;
        }
    }
    let controls = FlightInput {
        brake: true,
        ..Default::default()
    };
    let alive = plane.advance_in_air(pose, world, controls, dt, air, water);
    if !alive {
        plane.wreck(*pose);
    } else if plane.grounded
        && plane.dynamics.velocity.length_squared() < 0.0001
        && plane.dynamics.angular_velocity.length_squared() < 1e-6
    {
        plane.dynamics.velocity = Vec3::ZERO;
        plane.dynamics.angular_velocity = Vec3::ZERO;
    }
    if let Some(damage) = &mut plane.damage {
        scene.receive(world, damage);
    }
    if !alive {
        *parked = None;
    }
}

#[cfg(test)]
fn first_hit<const CULL: bool>(
    plane: &Aircraft, start: Camera, pose: Camera, body: &FallingBody, old: Pose, radius: f32,
) -> Option<(usize, sweep::Hit)> {
    bounds::Query::new(plane, start, pose, radius).first::<CULL>(body, old)
}

impl Aircraft {
    pub(crate) fn strike_piloted(
        &mut self,
        world: &World,
        start: Camera,
        camera: &mut Camera,
        bodies: &mut [FallingBody],
        contacts: &mut SettledBodies,
        scene: &mut destruction::Scene,
    ) {
        // In external view the display eye can be tens of metres away.
        // As in flight integration, present the actual pose to the damage
        // solver and only update the chase camera after a rewind.
        if let Some(end) = self.pilot.take() {
            let mut pose = end;
            self.strike_native(start, &mut pose, bodies, contacts, scene, false);
            if pose == end {
                self.pilot = Some(end);
            } else {
                *camera = Camera { far: camera.far, fov_y: camera.fov_y, ..pose };
                self.follow(camera, world);
            }
        } else {
            self.strike_native(start, camera, bodies, contacts, scene, false);
        }
    }

    pub(crate) fn strike_debris(
        &mut self,
        start: Camera,
        pose: &mut Camera,
        bodies: &mut [FallingBody],
        contacts: &mut SettledBodies,
        scene: &mut destruction::Scene,
    ) {
        self.strike_native(start, pose, bodies, contacts, scene, true);
    }

    fn strike_native(
        &mut self, start: Camera, pose: &mut Camera, bodies: &mut [FallingBody],
        contacts: &mut SettledBodies, scene: &mut destruction::Scene, parked: bool,
    ) {
        if bodies.is_empty() || !crate::physics::enabled() {
            return;
        }
        let end = *pose;
        let from = self.node(start).center;
        let to = self.node(end).center;
        let traveling = from != to || axes(start) != axes(end);
        // The static-static pair never entered the solver. Reject it
        // before gathering spatial buckets or rebuilding the posed hull.
        let still = !traveling
            && self.dynamics.velocity == Vec3::ZERO
            && self.dynamics.angular_velocity == Vec3::ZERO;
        if still && bodies.iter().all(FallingBody::sleeping) {
            return;
        }
        let broad = hull::Hull::broad_radius(self, end);
        let mut candidates = contacts.swept_candidates(bodies, from, to, broad);
        if still {
            candidates.retain(|&(i, _)| !bodies[i].sleeping());
        }
        if candidates.is_empty() {
            return;
        }
        let radius = hull::Hull::new(self, end).radius_from(self.dynamics.loading.center);
        candidates.retain(|&(i, old)| {
            let body = &bodies[i];
            sweep::reaches(from - old.center, to - body.world_pose().0,
                f64::from(radius + body.contact_radius()))
        });
        if candidates.is_empty() {
            return;
        }
        let mut graph = Graph::default();
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        let mut saved = Vec::new();
        let mut resolved = Vec::new();
        let model = damage::asset_for(self.kind());
        let mut before = self.node(end);
        let mut loads = [Load::default(); damage::COUNT];
        let mut work = 0.;
        // After a moving airframe stops at an impact, previously predicted
        // later contacts can be invalid. Sweep the remaining rock segments
        // against the stopped pose, excluding all rocks in the first impact.
        let mut stop: Option<f64> = None;
        loop {
            let path_start = if stop.is_some() { *pose } else { start };
            let query = bounds::Query::new(self, path_start, *pose, radius);
            let mut events = query.hits(
                bodies, &candidates, stop, &resolved, sweep::jobs::workers(),
            );
            events.sort_unstable_by(|a, b| {
                a.1.t
                    .total_cmp(&b.1.t)
                    .then_with(|| bodies[a.2].id.cmp(&bodies[b.2].id))
            });
            let mut resweep = false;
            // All contacts at one instant share the same aircraft node.
            // Sequentially resolving individual rocks lets an impulse on
            // one wing close an already resolved contact on the other.
            for group in events.chunk_by(|a, b| (a.1.t - b.1.t).abs() < 1e-8) {
                let t = group[0].1.t;
                let rewind = traveling && stop.is_none() && t < 1.;
                let saved_spin = self.dynamics.angular_velocity;
                if rewind {
                    let mass = &self.dynamics.loading;
                    let (q, spin) = crate::falling_body::rigid_rotation::rewind(
                        crate::physics::Rotation {
                            tensor: mass.inertia.as_dmat3(),
                            inverse: mass.inverse_inertia.as_dmat3(),
                        },
                        Quat::from_mat3(&axes(start)).normalize(),
                        Quat::from_mat3(&axes(end)).normalize(),
                        axes(end) * saved_spin,
                        t as f32,
                    );
                    apply_frame(pose, Mat3::from_quat(q));
                    pose.position = from.lerp(to, t) - (axes(*pose) * mass.center).as_dvec3();
                    self.dynamics.angular_velocity = axes(*pose).transpose() * spin;
                }
                let basis = axes(*pose);
                let sample = self.node(*pose);
                nodes.clear();
                edges.clear();
                saved.clear();
                nodes.push(sample);
                for &(station, hit, i, old) in group {
                    let rock = &mut bodies[i];
                    let (center, orientation) = rock.world_pose();
                    let spin = (t < 1.).then(|| rock.rewind_contact(old, t));
                    saved.push((
                        Pose {
                            center,
                            orientation,
                        },
                        spin,
                    ));
                    edges.push(Edge {
                        pair: [0, nodes.len()],
                        feature: station as u64,
                        point: hit.point,
                        constraint: Constraint::Contact {
                            normal: hit.normal,
                            friction: 0.53,
                        },
                    });
                    nodes.push(rock.node());
                }
                let reactions = graph.solve(&mut nodes, &edges, 12);
                let mut struck = false;
                let mut rubble = DVec3::ZERO;
                for ((&(station, hit, i, _), reaction), (end_pose, spin)) in
                    group.iter().zip(reactions).zip(saved.drain(..))
                {
                    let rock = &mut bodies[i];
                    if reaction.impulse.length_squared() < 1e-18 {
                        if let Some(spin) = spin {
                            rock.restore_contact(end_pose, spin);
                        }
                        continue;
                    }
                    struck = true;
                    if rewind {
                        resolved.push(i);
                    }
                    // Each rock contributes one first hit. Transfer its net
                    // reaction once and charge the accumulated normal work.
                    let site = rock.contact_site(hit.point);
                    let center = rock.world_pose().0;
                    let velocity = rock.world_velocity(center).as_dvec3();
                    rock.contact_reaction(site, -reaction.impulse);
                    if parked {
                        rubble += (rock.world_velocity(center).as_dvec3() - velocity) / site.inverse_mass;
                        let tally = &mut scene.rubble_contacts;
                        let impulse = reaction.impulse.length();
                        tally.contacts += 1;
                        tally.impulse_ns += impulse;
                        tally.peak_ns = tally.peak_ns.max(impulse);
                        tally.normal_loss_j += reaction.normal_loss;
                    }
                    contacts.wake_at(i, rock, end_pose.center);
                    let local = basis.transpose() * (hit.point - pose.position).as_vec3();
                    loads[station].apply(
                        basis.transpose() * reaction.impulse.as_vec3() / STEP,
                        local - model.structure[station].center,
                    );
                    work += reaction.normal_loss;
                }
                if !struck {
                    if rewind {
                        *pose = end;
                        self.dynamics.angular_velocity = saved_spin;
                    }
                    continue;
                }
                self.dynamics.velocity = nodes[0].velocity.as_vec3();
                self.dynamics.angular_velocity +=
                    basis.transpose() * (nodes[0].spin - sample.spin).as_vec3();
                if parked {
                    let plane = (self.dynamics.velocity.as_dvec3() - sample.velocity)
                        / sample.inverse_mass;
                    scene.rubble_contacts.exchange(plane, rubble);
                }
                if rewind {
                    before = sample;
                    resolved.sort_unstable();
                    stop = Some(t);
                    // A second rock can reach this stopped position even
                    // when its sweep missed the original moving airframe.
                    candidates =
                        contacts.swept_candidates(bodies, sample.center, sample.center, radius);
                    resweep = true;
                    break;
                }
            }
            if !resweep {
                break;
            }
        }
        if work <= 0. {
            return;
        }
        let incoming = work;
        if let Some(spawned) = self.direct_load(*pose, before, loads, &mut work) {
            scene.separate_on_contact(spawned);
        }
        if parked {
            scene.rubble_contacts.damage_j += incoming - work;
        }
    }

    /// The pressure resultant goes through the pulse origin. Use its
    /// exact lever arm on the most exposed *live* structural station.
    pub(crate) fn pressure(
        &mut self, pose: Camera, station: usize, origin: DVec3, impulse: DVec3,
        work: &mut f64, scene: &mut destruction::Scene,
    ) {
        debug_assert!(damage::live(self.attached(), station));
        let before = self.node(pose);
        let site = before.site(origin);
        let basis = axes(pose);
        self.dynamics.velocity = (before.velocity + impulse * site.inverse_mass).as_vec3();
        let spin = site.inverse_inertia * site.arm.cross(impulse);
        self.dynamics.angular_velocity += basis.transpose() * spin.as_vec3();
        let mut loads = [Load::default(); damage::COUNT];
        let local = basis.transpose() * (origin - pose.position).as_vec3();
        loads[station].apply(
            basis.transpose() * impulse.as_vec3() / STEP,
            local - damage::asset_for(self.kind()).structure[station].center,
        );
        if let Some(spawned) = self.direct_load(pose, before, loads, work) {
            scene.bodies.append(spawned);
        }
    }

    // A direct impulse does not excavate terrain. Only new station damage
    // debits the caller's work. Publish each new fragment exactly once.
    fn direct_load(
        &mut self, pose: Camera, before: Node, mut loads: [Load; damage::COUNT],
        work: &mut f64,
    ) -> Option<&mut Vec<destruction::Fragment>> {
        let model = damage::asset_for(self.kind());
        let basis = axes(pose);
        let after = self.node(pose);
        let accel = basis.transpose() * (after.velocity - before.velocity).as_vec3() / STEP;
        let alpha = basis.transpose() * (after.spin - before.spin).as_vec3() / STEP;
        for (i, part) in model.structure.iter().enumerate().skip(1) {
            if damage::live(self.attached(), i) {
                loads[i].force -=
                    (accel + alpha.cross(part.center - self.dynamics.loading.center)) * part.mass;
                loads[i].moment -= model.inertia[i] * alpha;
            }
        }
        self.enable_damage();
        self.parked_support = None;
        self.apply_structural_loads(self.presentation(pose), &loads, Some(work));
        // Rigid aircraft receive the impulse without a breakaway solver.
        self.damage.as_mut().map(|damage| &mut damage.fragments)
    }
}

#[cfg(test)]
#[path = "parked_panel_tests.rs"]
mod panel_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aircraft_model::Part;
    use frontier_world::{tree_felling::DetachedVoxelBody, vegetation::PlantVoxel, Cell, Material};

    fn stone(p: DVec3) -> FallingBody {
        let material = Material::Stone;
        let pivot = Cell::default();
        let mut rock = FallingBody::new(
            DetachedVoxelBody {
                pivot,
                module: None,
                voxels: vec![PlantVoxel {
                    cell: pivot,
                    material,
                    color: material.color(),
                }],
            },
            Vec3::ZERO,
            7,
        );
        rock.launch(p, Quat::IDENTITY, Vec3::ZERO, Vec3::ZERO);
        rock
    }

    #[test]
    fn highlands_clearance_parked_wheels_wake_after_excavation() {
        let mut world = World::highlands(93);
        let kind = ModelKind::Skyhawk;
        let plane = Aircraft {
            dynamics: Dynamics::for_kind(kind),
            grounded: true,
            engine_running: false,
            throttle: 0.,
            ..Default::default()
        };
        let pose = Camera {
            position: DVec3::new(-64., 5000. - f64::from(wheel_points(kind)[0].y) - 0.04, 128.),
            yaw: 0., pitch: 0., roll: 0., ..Camera::fixture()
        };
        let footings = wheel_points(kind).map(|p| {
            Cell::from_meters((pose.position + p.as_dvec3()).to_array())
        });
        world.set_batch(footings.map(|c| (c, Material::Stone)));
        let mut parked = Some((plane, pose));
        let mut scene = destruction::Scene::default();
        let air = Air { frame: None, fraction: 0., fallback: Vec3::ZERO };
        let mut tick = |p: &mut Option<_>, w: &mut World| {
            advance_parked(p, w, &mut scene, 1. / 30., air, None);
        };
        tick(&mut parked, &mut world);
        assert_eq!(parked.as_ref().unwrap().1.position, pose.position);
        assert!(parked.as_ref().unwrap().0.parked_support.is_some());
        world.set_batch(footings.map(|c| (c, Material::Air)));
        tick(&mut parked, &mut world);
        let (plane, after) = parked.unwrap();
        assert!(!plane.on_ground());
        assert!(after.position.y < pose.position.y);
    }

    #[test]
    fn highlands_clearance_parked_jet_wakes_on_fluid_only_edits() {
        let mut world = World::highlands(93);
        let kind = ModelKind::Sr71;
        let plane = Aircraft {
            dynamics: Dynamics::for_kind(kind), grounded: true,
            engine_running: false, right_engine_running: false, throttle: 0., right_power: 0.,
            ..Default::default()
        };
        let pose = Camera {
            position: DVec3::new(-64., 5000. - f64::from(wheel_points(kind)[0].y) - 0.04, 128.),
            yaw: 0., pitch: 0., roll: 0., ..Camera::fixture()
        };
        world.set_batch(wheel_points(kind).map(|p| {
            (Cell::from_meters((pose.position + p.as_dvec3()).to_array()), Material::Stone)
        }));
        let mut parked = Some((plane, pose));
        let mut scene = destruction::Scene::default();
        let air = Air { frame: None, fraction: 0., fallback: Vec3::ZERO };
        advance_parked(&mut parked, &mut world, &mut scene, 1. / 30., air, None);
        let support = parked.as_ref().unwrap().0.parked_support.as_ref().unwrap();
        let (_, c, _) = damage::asset_for(kind).cells[damage::NOSE].iter()
            .find(|(part, _, _)| *part == Part::Body).unwrap();
        let point = pose.position + ((c.as_vec3() + 0.5) * damage::EDGE).as_dvec3();
        world.set_fluid_occupancy([(Cell::from_meters(point.to_array()), true)]);
        assert!(world.matches_solid_snapshot(support));
        advance_parked(&mut parked, &mut world, &mut scene, 1. / 30., air, None);
        assert!(parked.is_none());
        assert!(!scene.bodies.is_empty());
        assert_eq!(scene.removed_cells, 0);
    }

    #[test]
    fn highlands_clearance_parked_lattice_follows_flex_and_detachment() {
        let kind = ModelKind::Da62;
        let mut plane = Aircraft { dynamics: Dynamics::for_kind(kind), ..Default::default() };
        plane.dynamics.wing_flex = [0.30, 0.];
        let pose = Camera::fixture();
        let (_, cell, _) = damage::asset_for(kind).cells[8].iter()
            .filter(|(part, _, _)| *part == Part::Body)
            .max_by_key(|(_, c, _)| (c.x, c.y, c.z)).unwrap();
        let rest = (cell.as_vec3() + 0.5) * damage::EDGE;
        let point = damage::flex_point(kind, rest, rest.x, plane.dynamics.wing_flex);
        assert!(hull::Hull::new(&plane, pose).contains(point));
        plane.dynamics.attached &= !(1 << 8);
        assert!(!hull::Hull::new(&plane, pose).contains(point));
    }

    #[test]
    fn highlands_clearance_jet_nose_blocks_walkers_and_fast_rocks() {
        let kind = ModelKind::Sr71;
        let mut plane = Aircraft {
            dynamics: Dynamics::for_kind(kind),
            grounded: true,
            ..Default::default()
        };
        let mut pose = Camera {
            position: DVec3::new(-2048., 5000., 1024.),
            yaw: 0., pitch: 0., roll: 0., ..Camera::fixture()
        };
        let (_, cell, _) = damage::asset_for(kind).cells[damage::NOSE].iter()
            .filter(|(part, _, _)| *part == Part::Body)
            .max_by_key(|(_, c, _)| (c.z, c.y, -c.x.abs())).unwrap();
        let p = (cell.as_vec3() + 0.5) * damage::EDGE;
        let point = pose.position + p.as_dvec3();
        assert!(p.z > 18.);
        let eye = point + DVec3::Y;
        let parked = (plane, pose);
        let reach = crate::shared_world::Reach::near(eye, None, Some(&parked));
        assert!(reach.parked_solid(Cell::from_meters(point.to_array())));
        assert!(reach.blocked(eye, Vec3::NEG_Y, 1.));
        plane = parked.0;
        if !crate::physics::enabled() { return; }
        let mut rocks = [stone(eye)];
        rocks[0].launch(eye, Quat::IDENTITY, Vec3::NEG_Y * 145., Vec3::ZERO);
        let mut contacts = SettledBodies::default();
        contacts.track_actors(true);
        contacts.advance(&mut rocks, &World::highlands(93), 1. / 60.);
        let mut scene = destruction::Scene::interactive();
        plane.strike_debris(pose, &mut pose, &mut rocks, &mut contacts, &mut scene);
        assert!(plane.dynamics.velocity.y < 0.);
        assert!(plane.damage.is_none());
    }

    #[test]
    fn simultaneous_parked_wing_contacts_do_not_reclose() {
        if !crate::physics::enabled() {
            return;
        }
        let mut plane = Aircraft {
            dynamics: Dynamics::for_kind(ModelKind::Da62),
            grounded: true,
            ..Default::default()
        };
        plane.enable_damage();
        let mut pose = Camera::fixture();
        pose.position = DVec3::new(0., 180., 0.);
        pose.yaw = 0.;
        pose.pitch = 0.;
        pose.roll = 0.;
        let model = damage::asset_for(plane.kind());
        // Touch both wing tips from above in one slice. Rolling away
        // from one stone closes the opposite contact again.
        let mut rocks = [8usize, 16].map(|station| {
            let (_, cell, _) = model.cells[station]
                .iter()
                .filter(|(part, _, _)| *part == Part::Body)
                .max_by_key(|(_, p, _)| p.y)
                .unwrap();
            let p = (cell.as_vec3() + 0.5) * damage::EDGE;
            let point = pose.position + (axes(pose) * p).as_dvec3() + DVec3::Y * 0.06;
            let mut body = stone(point);
            body.launch(point, Quat::IDENTITY, Vec3::NEG_Y, Vec3::ZERO);
            body
        });
        let hits = rocks.each_ref().map(|rock| {
            let (center, orientation) = rock.world_pose();
            let (_, hit) = first_hit::<true>(
                &plane,
                pose,
                pose,
                rock,
                Pose {
                    center,
                    orientation,
                },
                hull::Hull::new(&plane, pose).radius_from(plane.dynamics.loading.center),
            )
            .unwrap();
            assert!(hit.normal.y < -0.99);
            hit
        });
        let mut scene = destruction::Scene::interactive();
        let mut contacts = SettledBodies::default();
        plane.strike_debris(pose, &mut pose, &mut rocks, &mut contacts, &mut scene);
        assert!(plane.dynamics.velocity.y < 0.);
        assert!(scene.bodies.is_empty());
        for (rock, hit) in rocks.iter().zip(hits) {
            let v =
                plane.node(pose).site(hit.point).velocity - rock.contact_site(hit.point).velocity;
            assert!(v.dot(hit.normal) >= -1e-6, "still closing: {v:?}");
        }
    }

    #[test]
    fn highlands_clearance_piloted_wing_sweeps_a_settled_cell_in_both_views() {
        if !crate::physics::enabled() { return; }
        let mut world = World::highlands(93);
        let floor = Cell { x: -341790, y: 80000, z: -90466 };
        world.set(floor, Material::Stone);
        let dt = crate::physics::seconds(crate::physics::BODY);
        for chase in [false, true] {
            let mut contacts = SettledBodies::default();
            let at = Cell { y: floor.y + 2, ..floor };
            let mut rocks = [stone(DVec3::from_array(at.center_m()))];
            for _ in 0..120 { contacts.advance(&mut rocks, &world, dt); }
            assert!(rocks[0].sleeping());
            contacts.track_actors(true);
            contacts.advance(&mut rocks, &world, dt);
            let mut plane = Aircraft {
                dynamics: Dynamics::for_kind(ModelKind::Da62), ..Default::default()
            };
            plane.enable_damage();
            plane.dynamics.velocity = Vec3::NEG_Y * 6.;
            let (_, c, _) = damage::asset_for(plane.kind()).cells[8].iter()
                .find(|(part, _, _)| *part == Part::Body).unwrap();
            let mid = rocks[0].world_pose().0 - ((c.as_vec3() + 0.5) * damage::EDGE).as_dvec3();
            let start = Camera {
                position: mid + DVec3::Y, yaw: 0., pitch: 0., roll: 0., ..Camera::fixture()
            };
            let mut camera = Camera { position: mid - 2. * DVec3::Y, ..start };
            if chase { plane.follow(&mut camera, &world); }
            let mut scene = destruction::Scene::interactive();
            plane.strike_piloted(&world, start, &mut camera, &mut rocks, &mut contacts, &mut scene);
            assert_eq!(scene.rubble_contacts.contacts, 0);
            let hit = plane.exterior_pose().unwrap_or(camera);
            assert_eq!(plane.exterior_pose().is_some(), chase);
            assert!(hit.position.y > mid.y && hit.position.y < start.position.y);
            assert!(rocks[0].node().velocity.y < -1.);
            assert!(!rocks[0].sleeping());
            if chase {
                let mut expected = hit;
                plane.follow(&mut expected, &world);
                assert!(camera == expected);
            }
            assert_eq!(world.material(floor), Material::Stone);
            assert!(plane.damage.as_ref().unwrap().impacts.is_empty());
        }
    }

    #[test]
    fn highlands_clearance_falling_wood_crosses_a_piloted_wing_between_frames() {
        if !crate::physics::enabled() { return; }
        let world = World::highlands(8);
        let mut plane = Aircraft {
            dynamics: Dynamics::for_kind(ModelKind::Da62), ..Default::default()
        };
        plane.enable_damage();
        let mut pose = Camera {
            position: DVec3::new(-6500., 5000., -1800.),
            yaw: 0., pitch: 0., roll: 0., ..Camera::fixture()
        };
        let (_, c, _) = damage::asset_for(plane.kind()).cells[8].iter()
            .find(|(part, _, _)| *part == Part::Body).unwrap();
        let p = pose.position + ((c.as_vec3() + 0.5) * damage::EDGE).as_dvec3();
        let mut branch = FallingBody::new(DetachedVoxelBody {
            pivot: Cell::default(), module: None,
            voxels: (-2..=2).map(|x| PlantVoxel {
                cell: Cell { x, ..Default::default() },
                material: Material::Wood, color: Material::Wood.color(),
            }).collect(),
        }, Vec3::ZERO, 7);
        let dt = crate::physics::seconds(crate::physics::BODY);
        branch.launch(p + DVec3::Y * 0.8, Quat::IDENTITY, Vec3::NEG_Y * (1.6 / dt), Vec3::ZERO);
        let mut bodies = [branch];
        let mut contacts = SettledBodies::default();
        contacts.track_actors(true);
        contacts.advance(&mut bodies, &world, dt);
        assert!(bodies[0].world_pose().0.y < p.y - 0.5);
        let mut scene = destruction::Scene::interactive();
        plane.strike_piloted(&world, pose, &mut pose, &mut bodies, &mut contacts, &mut scene);
        assert!(bodies[0].world_pose().0.y > p.y);
        assert!(plane.damage.as_ref().unwrap().peak_seen > 0.);
        assert_eq!(scene.removed_cells, 0);
    }

    #[test]
    fn moving_parked_wing_stops_on_the_first_stationary_stone() {
        if !crate::physics::enabled() {
            return;
        }
        let mut plane = Aircraft {
            dynamics: Dynamics::for_kind(ModelKind::Da62),
            grounded: true,
            ..Default::default()
        };
        plane.enable_damage();
        plane.dynamics.velocity = Vec3::NEG_Y * 6.;
        let mut mid = Camera::fixture();
        mid.position = DVec3::new(-42., 120., 100.);
        mid.yaw = 0.;
        mid.pitch = 0.;
        mid.roll = 0.;
        let (_, cell, _) = damage::asset_for(plane.kind()).cells[8]
            .iter()
            .find(|(part, _, _)| *part == Part::Body)
            .unwrap();
        let at = mid.position + (axes(mid) * ((cell.as_vec3() + 0.5) * damage::EDGE)).as_dvec3();
        // Reverse storage order. Neither end pose intersects either stone.
        let mut rocks = [stone(at - DVec3::Y), stone(at)];
        let mut start = mid;
        start.position.y += 1.;
        let mut end = mid;
        end.position.y -= 2.;
        let mut scene = destruction::Scene::interactive();
        let mut contacts = SettledBodies::default();
        let before = plane.node(end);
        plane.strike_debris(start, &mut end, &mut rocks, &mut contacts, &mut scene);
        assert!(end.position.y > mid.position.y && end.position.y < start.position.y);
        let hit = rocks[1].node();
        assert!(hit.velocity.y < -1.);
        assert_eq!(rocks[0].node().velocity, DVec3::ZERO);
        let after = plane.node(end);
        let change = (after.velocity - before.velocity) / before.inverse_mass
            + hit.velocity / hit.inverse_mass;
        assert!(change.length() < 0.002, "net impulse {change:?}");
        assert!(scene.bodies.is_empty());
    }

    #[test]
    fn parked_wing_intercepts_a_fast_rock_once_and_retains_damage_on_restore() {
        if !crate::physics::enabled() {
            return;
        }
        let mut plane = Aircraft {
            dynamics: Dynamics::for_kind(ModelKind::Da62),
            grounded: true,
            ..Default::default()
        };
        plane.enable_damage();
        let mut pose = Camera::fixture();
        pose.position = DVec3::new(24., 560., 30.);
        pose.pitch = 0.;
        pose.yaw = 0.;
        pose.roll = 0.;
        let model = damage::asset_for(plane.kind());
        let (_, cell, _) = model.cells[8]
            .iter()
            .find(|(part, _, _)| *part == Part::Body)
            .unwrap();
        let point =
            pose.position + (axes(pose) * ((cell.as_vec3() + 0.5) * damage::EDGE)).as_dvec3();
        let material = Material::Stone;
        let voxels = (-1..=1)
            .flat_map(|x| {
                (-1..=1).flat_map(move |y| {
                    (-1..=1).map(move |z| PlantVoxel {
                        cell: Cell { x, y, z },
                        material,
                        color: material.color(),
                    })
                })
            })
            .collect();
        let mut rock = FallingBody::new(
            DetachedVoxelBody {
                pivot: Cell::default(),
                module: None,
                voxels,
            },
            Vec3::ZERO,
            7,
        );
        rock.launch(
            point + DVec3::Y * 0.8,
            Quat::IDENTITY,
            Vec3::NEG_Y * 145.,
            Vec3::ZERO,
        );
        let mut rocks = [rock];
        let mut contacts = SettledBodies::default();
        contacts.track_actors(true);
        contacts.advance(
            &mut rocks,
            &World::new(7),
            crate::physics::seconds(crate::physics::BODY),
        );
        let mut scene = destruction::Scene::interactive();
        let initial = rocks[0].node();
        let full = plane.attached();
        let total_mass = plane.dynamics.loading.mass;
        plane.strike_debris(pose, &mut pose, &mut rocks, &mut contacts, &mut scene);
        assert!(rocks[0].world_pose().0.y > point.y);
        assert!(plane.damage.as_ref().unwrap().peak_seen > 0.);
        assert_ne!(full, plane.attached());
        let final_rock = rocks[0].node();
        let transfer = scene.rubble_contacts;
        assert_eq!(transfer.contacts, 1);
        assert_eq!(transfer.two_way_groups, 1);
        assert!(transfer.normal_loss_j >= transfer.damage_j && transfer.damage_j > 0.);
        assert!(transfer.json()["strongest_residual"].as_f64().unwrap() < 1e-4);
        let mut p = final_rock.velocity / final_rock.inverse_mass
            + plane.dynamics.velocity.as_dvec3() * f64::from(plane.dynamics.loading.mass);
        let mut kg = plane.dynamics.loading.mass;
        for piece in &scene.bodies {
            kg += piece.shape.mass;
            p += piece.velocity.as_dvec3() * f64::from(piece.shape.mass);
        }
        assert!((p - initial.velocity / initial.inverse_mass).length() < 0.02);
        assert!((kg - total_mass).abs() < 0.05);
        let bytes = plane.encode_checkpoint(pose, 7).unwrap();
        let (restored, _) = Aircraft::decode_checkpoint(&bytes, 7).unwrap();
        assert_eq!(restored.attached(), plane.attached());
        assert_ne!(full, restored.attached());
        assert!(restored.damage.as_ref().unwrap().fragments.is_empty());
    }
}
