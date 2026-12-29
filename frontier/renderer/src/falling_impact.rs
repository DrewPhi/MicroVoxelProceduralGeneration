//! Send the dissipated work from actual rigid contacts to native voxel bonds.
//! The collision response has already applied the impulse to the rigid bodies.
use super::{destruction, fracture, FallingBody};
use frontier_world::{voxel_size, Cell, World};
use glam::{DVec3, Quat, Vec3};
use std::collections::HashMap;

#[derive(Clone, Copy)]
pub(super) struct BodySite {
    id: u64,
    cell: Cell,
    offset: Vec3,
    inverse: Quat,
}

impl BodySite {
    pub(super) fn at(body: &FallingBody, cell: Cell, point: DVec3) -> Self {
        let (center, rotation) = body.face_pose(cell);
        let inverse = rotation.conjugate();
        Self {
            id: body.id,
            cell,
            offset: inverse * (point - center).as_vec3(),
            inverse,
        }
    }
}

pub(super) enum Surface {
    Terrain(destruction::Contact),
    Body(BodySite),
    Charge,
}

/// Track admitted work per simulation session. Charge large joints only
/// at installation so stale and superseded worker results cannot be billed
/// twice. Residual work includes inelastic loss and pending reservations.
#[derive(Default, Debug)]
pub(crate) struct CollisionLedger {
    pub impacts: u64,
    pub input_j: f64,
    pub crush_j: f64,
    pub bond_j: f64,
    pub faces: u64,
    pub excavation_j: f64,
    pub exported_cells: u64,
    pub retained_cells: u64,
    pub launch_j: f64,
    pub splits: u64,
    pub peak_mass_error_kg: f64,
    pub peak_linear_error_ns: f64,
    pub peak_angular_error_nms: f64,
    pub peak_split_error_j: f64,
    pub joint_j: f64,
    pub recoil_j: f64,
}

impl CollisionLedger {
    // Compare about the parent's actual centre. Orbital angular momentum
    // becomes important when a rapidly spinning slab separates into pieces.
    pub(super) fn split(&mut self, parent: &FallingBody, children: &[FallingBody], recoil_j: f64) {
        let moments = |b: &FallingBody| {
            let mass = f64::from(b.mass);
            let v = b.velocity.as_dvec3();
            let w = b.angular.as_dvec3();
            let spin = b.inertia.world(b.rotation) * w * mass;
            let p = v * mass;
            let l = spin + (b.center - parent.center).cross(p);
            let ke = 0.5 * (v.dot(p) + w.dot(spin));
            (mass, p, l, ke)
        };
        let (mut mass, mut p, mut l, mut ke) = moments(parent);
        ke += recoil_j;
        for child in children {
            let (m, v, spin, e) = moments(child);
            mass -= m;
            p -= v;
            l -= spin;
            ke -= e;
        }
        self.splits += 1;
        self.peak_mass_error_kg = self.peak_mass_error_kg.max(mass.abs());
        self.peak_linear_error_ns = self.peak_linear_error_ns.max(p.length());
        self.peak_angular_error_nms = self.peak_angular_error_nms.max(l.length());
        self.peak_split_error_j = self.peak_split_error_j.max(ke.abs());
    }

    pub(crate) fn unallocated_j(&self) -> f64 {
        self.input_j
            - self.crush_j
            - self.bond_j
            - self.excavation_j
            - self.launch_j
            - self.joint_j
            - self.recoil_j
    }
}

pub(crate) struct CollisionWork {
    mover: BodySite,
    surface: Surface,
    impulse: Vec3,
    duration: f32,
    speed: f32,
    joules: f32,
    span: f32,
}

const CONTACT_DEPTH: f32 = 0.18;

impl CollisionWork {
    // The charge has already delivered its impulse. Route only its residual
    // work to the same native crush, bond and joint checks as a blunt hit.
    pub(crate) fn charge(
        body: &FallingBody, cell: Cell, point: DVec3, impulse: Vec3, speed: f32, budget: f32,
    ) -> Option<Self> {
        Self::new(
            BodySite::at(body, cell, point), Surface::Charge, impulse, speed, body.radius * 2.,
        ).limit_work(budget)
    }

    pub(super) fn active(closing_speed: f32, impulse: f32) -> bool {
        // The contact solver also reports small support corrections. Their
        // velocities do not describe an impact across a native cell.
        closing_speed >= (2. * destruction::GRAVITY * voxel_size() as f32).sqrt()
            && crate::physics::stopping_work(closing_speed, impulse) >= 1.
    }

    pub(super) fn new(
        mover: BodySite,
        surface: Surface,
        impulse: Vec3,
        closing_speed: f32,
        span: f32,
    ) -> Self {
        Self {
            mover,
            surface,
            impulse,
            duration: (voxel_size() as f32 * CONTACT_DEPTH / closing_speed).clamp(0.0012, 0.018),
            speed: closing_speed,
            joules: crate::physics::stopping_work(closing_speed, impulse.length()),
            span,
        }
    }
    pub(super) fn limit_work(mut self, lost: f32) -> Option<Self> {
        self.joules = self.joules.min(lost);
        (self.joules >= 1.).then_some(self)
    }
}

/// Solve against the material that actually occupied the contact. All impacted
/// bodies retain their indices until water wakes have consumed the same tick.
#[cfg(test)]
pub(crate) fn apply(
    impacts: &mut Vec<CollisionWork>,
    world: &mut World,
    bodies: &mut [FallingBody],
    fractures: &mut fracture::Fractures,
) -> Vec<Cell> {
    apply_into(impacts, world, bodies, fractures, None)
}

impl FallingBody {
    pub(crate) fn launch_spall(
        &mut self,
        normal: Vec3,
        impulse: Vec3,
        available: f64,
        input: f32,
    ) -> f64 {
        // Translational work only. A tall timber spall must not inherit
        // the spontaneous trunk-toppling spin of a newly felled tree.
        self.angular = Vec3::ZERO;
        // A fixed 192-cell excavation window could otherwise launch
        // an isolated flake at an arbitrarily high speed using the entire
        // stopping energy of a mountain. Use the speed implied by W=Jv/2.
        let speed = ((2. * available.max(0.) / f64::from(self.mass)).sqrt() as f32)
            .min(impulse.dot(normal).abs() / self.mass)
            .min(2. * input / impulse.length().max(f32::MIN_POSITIVE));
        self.velocity = normal.normalize_or_zero() * speed;
        f64::from(self.kinetic_energy())
    }
}

pub(crate) fn apply_into(
    impacts: &mut Vec<CollisionWork>,
    world: &mut World,
    bodies: &mut [FallingBody],
    fractures: &mut fracture::Fractures,
    mut ejecta: Option<&mut Vec<FallingBody>>,
) -> Vec<Cell> {
    if impacts.is_empty() {
        return Vec::new();
    }
    let indices: HashMap<_, _> = bodies
        .iter()
        .enumerate()
        .map(|(i, body)| (body.id, i))
        .collect();
    let mut cuts = Vec::new();
    for impact in impacts.drain(..) {
        fractures.ledger.impacts += 1;
        fractures.ledger.input_j += f64::from(impact.joules);
        // A flexible twig cannot deliver the kinetic energy of the entire
        // tree through a single cell. Bound local fracture and excavation by
        // the wood actually moving into the contact patch. The rigid solver
        // still exchanges the full impulse. Remaining loss is deformation.
        let local_work = |site: BodySite| {
            let Some(&index) = indices.get(&site.id) else {
                return 0.;
            };
            let body = &bodies[index];
            let wood = frontier_world::Material::Wood;
            if body.local_material(site.cell) != Some(wood) {
                return impact.joules;
            }
            let mut cells = 0;
            let p = site.cell;
            for x in p.x - 3..=p.x + 3 {
                for y in p.y - 3..=p.y + 3 {
                    for z in p.z - 3..=p.z + 3 {
                        if body.local_material(Cell { x, y, z }) == Some(wood) {
                            cells += 1;
                        }
                    }
                }
            }
            let mass = cells as f32 * super::density(wood) as f32 * voxel_size().powi(3) as f32;
            impact.joules.min(0.5 * mass * impact.speed.powi(2))
        };
        let mut work = local_work(impact.mover);
        if let Surface::Body(other) = impact.surface {
            work = work.min(local_work(other));
        }
        let mut break_at = |site: BodySite, impulse: Vec3, work: &mut f32| {
            let Some(&index) = indices.get(&site.id) else {
                return;
            };
            let body = &mut bodies[index];
            let Some(material) = body.local_material(site.cell) else {
                return;
            };
            // A single cell has no internal bonds. A blunt collision must
            // also supply the work to crush the contact voxel before a chip
            // can spall off intact stone. Focused mining uses its own path.
            if body.grids.cells.len() == 1 {
                return;
            }
            // Wood can compress across the same contact depth used to
            // compute the impact duration. Charge that work before brittle
            // failure, so support chatter cannot shred a falling trunk.
            let depth = match material {
                frontier_world::Material::Stone => 1.,
                frontier_world::Material::Wood => CONTACT_DEPTH,
                _ => 0.,
            };
            if depth > 0. {
                let crush = destruction::toughness(material) * voxel_size().powi(3) as f32 * depth;
                if *work < crush {
                    return;
                }
                *work -= crush;
                fractures.ledger.crush_j += f64::from(crush);
            }
            let load = site.inverse * impulse / impact.duration;
            let cost = voxel_size() as f32;
            let patch = if impact.joules > 500. && body.radius > 8. * cost {
                3
            } else {
                2
            };
            let initial = *work;
            let faces = body.cracks.len();
            let local = body.propagate_impact(site.cell, site.offset, load, work, patch);
            fractures.ledger.faces += (body.cracks.len() - faces) as u64;
            fractures.ledger.bond_j += f64::from(initial) - f64::from(*work);
            let joint = if body.stone.is_some()
                && crate::woodland_volume::render_option("FRONTIER_IMPACT_JOINTS", false)
            {
                super::rock_runs::Joint::from_contact(body, site.cell, load, *work)
            } else {
                None
            };
            if local || joint.is_some() {
                fractures.queue_contact(site.id, joint);
            }
        };
        let mut mover_work = work * 0.5;
        break_at(impact.mover, impact.impulse, &mut mover_work);
        match impact.surface {
            // The spent charge vents its half of the loss. It owns neither
            // terrain cells nor a second body in the fracture queue.
            Surface::Charge => {}
            Surface::Body(other) => {
                let mut target_work = work * 0.5;
                break_at(other, -impact.impulse, &mut target_work);
            }
            Surface::Terrain(contact) => {
                if world.blocking_material(contact.hit.cell) == contact.hit.material {
                    let (count, spent, launch) = destruction::excavate_into(
                        world,
                        destruction::Impact {
                            contact,
                            impulse: impact.impulse,
                            energy: work * 0.5,
                        },
                        impact.span,
                        |cell| cuts.push(cell),
                        ejecta.as_deref_mut(),
                    );
                    if ejecta.is_some() {
                        fractures.ledger.retained_cells += count as u64;
                    } else {
                        fractures.ledger.exported_cells += count as u64;
                    }
                    fractures.ledger.launch_j += launch;
                    fractures.ledger.excavation_j += spent;
                }
            }
        }
    }
    cuts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::falling_body::{contacts::SettledBodies, STEP};
    use frontier_world::{tree_felling::DetachedVoxelBody, vegetation::PlantVoxel, Material};

    fn block(pivot: Cell, dims: [i64; 3], material: Material) -> FallingBody {
        let mut voxels = Vec::new();
        for x in 0..dims[0] {
            for y in 0..dims[1] {
                for z in 0..dims[2] {
                    voxels.push(PlantVoxel {
                        cell: Cell {
                            x: pivot.x + x,
                            y: pivot.y + y,
                            z: pivot.z + z,
                        },
                        material,
                        color: material.color(),
                    });
                }
            }
        }
        FallingBody::new(
            DetachedVoxelBody {
                pivot,
                voxels,
                module: None,
            },
            Vec3::ZERO,
            7,
        )
    }

    fn count(bodies: &[FallingBody]) -> usize {
        bodies
            .iter()
            .map(|body| body.grids.cells.iter().filter(|&&v| v >> 24 != 0).count())
            .sum()
    }

    fn floor(center: Cell, material: Material) -> World {
        let mut world = World::new(7);
        world.set_batch((-12..=12).flat_map(|x| {
            (-12..=12).flat_map(move |z| {
                (0..3).map(move |y| {
                    (
                        Cell {
                            x: center.x + x,
                            y: center.y - y,
                            z: center.z + z,
                        },
                        material,
                    )
                })
            })
        }));
        world
    }

    #[test]
    fn highlands_clearance_fast_slab_strikes_and_loses_a_one_cell_support() {
        let mut world = World::highlands(19);
        let post = Cell { x: -(1 << 25), y: 80000, z: 1 << 25 };
        world.set(post, Material::Snow);
        let mut slab = block(
            Cell { x: post.x - 1, y: post.y + 4, z: post.z - 1 },
            [3, 1, 3],
            Material::Stone,
        );
        // The unrotated slab passes completely through the post in a tick
        // unless we sweep occupied cells between the four outer columns.
        slab.velocity = -Vec3::Y * (6. * voxel_size() as f32 / STEP);
        let mut scene = SettledBodies::default();
        let mut bodies = [slab];
        scene.advance(&mut bodies, &world, STEP);
        assert!(bodies[0].resting);
        assert!(bodies[0].anchors.iter().all(|a| a.cell == post));
        assert_eq!(scene.impacts.len(), 1);
        let landed = bodies[0].center;
        let mut fractures = fracture::Fractures::default();
        let cuts = apply(&mut scene.impacts, &mut world, &mut bodies, &mut fractures);
        assert_eq!(cuts, [post]);
        assert_eq!(world.blocking_material(post), Material::Air);
        assert_eq!(fractures.ledger.exported_cells, 1);
        scene.advance(&mut bodies, &world, STEP);
        assert!(!bodies[0].resting);
        assert!(bodies[0].center.y < landed.y);
    }

    #[test]
    fn highlands_clearance_thin_post_stops_slow_slab_and_oblique_cube() {
        let mut world = World::highlands(19);
        let post = Cell { x: -640, y: 80000, z: 128 };
        world.set(post, Material::Stone);
        for width in [1, 3, 11] {
            let pivot = Cell { x: post.x - width / 2, y: post.y + 2, z: post.z - width / 2 };
            let mut slab = block(pivot, [width, 1, width], Material::Stone);
            if width == 1 {
                slab.rotation = Quat::from_rotation_y(std::f32::consts::FRAC_PI_4);
            }
            for _ in 0..60 {
                slab.advance(&world, STEP);
            }
            assert!(slab.resting, "width {width}");
            assert!(slab.anchors.iter().all(|a| a.cell == post));
            let height = slab.center.y - post.center_m()[1];
            assert!((height - voxel_size()).abs() < 0.002);
        }
    }

    #[test]
    fn highlands_clearance_thin_two_posts_share_the_same_landing() {
        let mut world = World::empty(19);
        let left = Cell { x: 1, y: 0, z: 5 };
        let right = Cell { x: 9, ..left };
        world.set_batch([(right, Material::Stone), (left, Material::Stone)]);
        // Both posts fit between the Z extrema of the middle probe bin.
        // Neither post alone carries the center at (5, 5).
        let mut slab = block(Cell { x: 0, y: 2, z: 0 }, [11, 1, 11], Material::Stone);
        for _ in 0..60 {
            slab.advance(&world, STEP);
        }
        assert!(slab.resting);
        assert_eq!(slab.rotation, Quat::IDENTITY);
        for post in [left, right] {
            assert!(slab.anchors.iter().any(|a| a.cell == post));
        }
        world.set(right, Material::Air);
        slab.advance(&world, STEP);
        assert!(!slab.resting);
    }

    #[test]
    fn highlands_clearance_thin_post_precedes_floor_and_replacement_survives_stale_damage() {
        let mut world = World::highlands(19);
        let post = Cell { x: -640, y: 80000, z: 128 };
        world.set_batch((-1..=1).flat_map(|x| (-1..=1).map(move |z| {
            (Cell { x: post.x + x, y: post.y - 2, z: post.z + z }, Material::Stone)
        })));
        world.set(post, Material::Snow);
        let mut cube = block(Cell { y: post.y + 4, ..post }, [1; 3], Material::Stone);
        cube.rotation = Quat::from_rotation_y(std::f32::consts::FRAC_PI_4);
        cube.velocity = -Vec3::Y * (8. * voxel_size() as f32 / STEP);
        let mut scene = SettledBodies::default();
        let mut bodies = [cube];
        scene.advance(&mut bodies, &world, STEP);
        assert!(bodies[0].resting);
        assert!(bodies[0].anchors.iter().all(|a| a.cell == post));
        assert_eq!(scene.impacts.len(), 1);
        world.set_batch([(post, Material::Air), (post, Material::Wood)]);
        let mut fractures = fracture::Fractures::default();
        let cuts = apply(&mut scene.impacts, &mut world, &mut bodies, &mut fractures);
        assert!(cuts.is_empty());
        assert_eq!(world.blocking_material(post), Material::Wood);
        assert_eq!(fractures.ledger.excavation_j, 0.);
    }

    #[test]
    fn highlands_clearance_thin_post_outside_oblique_cube_is_a_miss() {
        let mut world = World::empty(19);
        let post = Cell { x: -640, y: 80000, z: 128 };
        world.set(post, Material::Stone);
        // The two world-aligned bounds intersect. The diagonal axis of
        // the rotated cube separates it from the corner of the post.
        let start = Cell { x: post.x + 1, y: post.y + 4, z: post.z + 1 };
        let mut cube = block(start, [1; 3], Material::Stone);
        cube.rotation = Quat::from_rotation_y(std::f32::consts::FRAC_PI_4);
        cube.velocity = -Vec3::Y * (8. * voxel_size() as f32 / STEP);
        cube.advance(&world, STEP);
        assert!(cube.center.y < post.center_m()[1] - voxel_size());
        assert!(cube.anchors.is_empty());
    }

    #[test]
    fn highlands_clearance_cut_releases_stack_in_either_storage_order() {
        if !crate::physics::enabled() {
            return;
        }
        let mut world = World::highlands(19);
        let floor = Cell { x: -640, y: 80000, z: 128 };
        let remote = Cell { x: floor.x + 256, ..floor };
        world.set_batch([(floor, Material::Stone), (remote, Material::Stone)]);
        let stone = |p: Cell, rise| block(Cell { y: p.y + rise, ..p }, [1; 3], Material::Stone);
        let mut bodies = [stone(floor, 2), stone(floor, 6), stone(remote, 2)];
        let mut scene = SettledBodies::default();
        for _ in 0..120 {
            scene.advance(&mut bodies, &world, STEP);
        }
        assert!(bodies.iter().all(FallingBody::sleeping));
        let mut reversed = bodies.clone();
        reversed.reverse();
        let mut second = SettledBodies::default();
        second.advance(&mut reversed, &world, 0.);
        let before = bodies.each_ref().map(FallingBody::world_pose);
        world.set(floor, Material::Air);
        for _ in 0..12 {
            scene.advance(&mut bodies, &world, STEP);
            second.advance(&mut reversed, &world, STEP);
            for (a, b) in bodies.iter().zip(reversed.iter().rev()) {
                assert_eq!(a.world_pose(), b.world_pose());
                assert_eq!(a.sleeping(), b.sleeping());
            }
            for i in 0..2 {
                assert!(!bodies[i].sleeping());
                assert!(bodies[i].center.y < before[i].0.y);
            }
            assert!(bodies[2].sleeping());
            assert_eq!(bodies[2].world_pose(), before[2]);
        }
    }

    #[test]
    fn impact_work_depends_on_mass_and_speed_and_conserves_native_fragments() {
        let ground = Cell {
            x: -123,
            y: 520,
            z: 18,
        };
        let simulate = |material, speed, dims: [i64; 3], ground_material| {
            let mut world = floor(ground, ground_material);
            let height = if speed == 0. { 1 } else { 8 };
            let mut body = block(
                Cell {
                    y: ground.y + height,
                    ..ground
                },
                dims,
                material,
            );
            body.velocity = -Vec3::Y * speed;
            // A slightly tilted landing exercises a corner impulse, as a
            // toppling body or boulder would deliver at first contact.
            if speed > 0. {
                body.rotation = Quat::from_rotation_x(0.30);
            }
            let mut bodies = vec![body];
            let initial = count(&bodies);
            let mut contacts = SettledBodies::default();
            let mut fractures = fracture::Fractures::default();
            let mut removed = 0;
            for _ in 0..40 {
                contacts.advance(&mut bodies, &world, STEP);
                removed += apply(
                    &mut contacts.impacts,
                    &mut world,
                    &mut bodies,
                    &mut fractures,
                )
                .len();
                fractures.finish(&mut bodies);
            }
            let cracked: usize = bodies.iter().map(|b| b.cracks.len()).sum();
            assert_eq!(count(&bodies), initial);
            let ledger = &fractures.ledger;
            assert_eq!(ledger.exported_cells, removed as u64);
            assert_eq!(ledger.excavation_j > 0., removed > 0);
            assert!(
                ledger.unallocated_j() >= -1e-6 * ledger.input_j,
                "{ledger:?}"
            );
            eprintln!("impact ledger {ledger:?}");
            (bodies.len(), removed, cracked)
        };

        let quiet = simulate(Material::Wood, 0., [7, 2, 3], Material::Soil);
        let wood = simulate(Material::Wood, 18., [7, 2, 3], Material::Soil);
        let boulder_soil = simulate(Material::Stone, 22., [8, 8, 8], Material::Soil);
        let boulder_rock = simulate(Material::Stone, 22., [8, 8, 8], Material::Stone);
        eprintln!("quiet {quiet:?}, wood {wood:?}, boulder on soil {boulder_soil:?}, boulder on rock {boulder_rock:?}");
        assert_eq!(quiet, (1, 0, 0));
        assert!(
            wood.0 > 1,
            "heavy impact must separate actual native pieces"
        );
        assert!(boulder_soil.1 > 0 && boulder_soil.1 > boulder_rock.1);
    }

    #[test]
    fn retained_material_can_reenter_the_solver_and_open_another_support() {
        if !crate::physics::enabled() {
            return;
        }
        let mut world = World::new(7);
        let c = Cell {
            x: -80,
            y: 10000,
            z: 0,
        };
        let d = Cell { x: c.x + 1, ..c };
        let ceiling = Cell { y: c.y + 4, ..c };
        world.set_batch([
            (c, Material::Soil),
            (d, Material::Sand),
            (ceiling, Material::Snow),
        ]);
        let mut bodies = vec![block(Cell { y: c.y + 1, ..c }, [1; 3], Material::Stone)];
        let contact = destruction::Contact {
            hit: frontier_world::RayHit {
                cell: c,
                normal: [0, 1, 0],
                material: Material::Soil,
                distance: 0.,
            },
            point: DVec3::from_array(c.center_m()),
            normal: Vec3::Y,
            local: Vec3::ZERO,
            node: 0,
            fraction: 0.,
        };
        let mut impacts = vec![CollisionWork::new(
            BodySite::at(&bodies[0], Cell::default(), bodies[0].center),
            Surface::Terrain(contact),
            Vec3::Y * (bodies[0].mass * 140.),
            140.,
            0.3,
        )];
        let mut fragments = vec![];
        let mut jobs = fracture::Fractures::default();
        let cuts = apply_into(
            &mut impacts,
            &mut world,
            &mut bodies,
            &mut jobs,
            Some(&mut fragments),
        );
        assert_eq!(cuts, [c, d]);
        assert_eq!(fragments.len(), 1);
        let piece = &fragments[0];
        let kg = 3000. * voxel_size().powi(3);
        assert!((f64::from(piece.mass) - kg).abs() < 1e-6);
        assert_eq!(count(&fragments), 2);
        assert!(piece.velocity.y > 0.);
        assert_eq!(jobs.ledger.retained_cells, 2);
        assert_eq!(jobs.ledger.exported_cells, 0);
        assert!(jobs.ledger.launch_j + jobs.ledger.excavation_j <= jobs.ledger.input_j * 0.105001);
        let mut contacts = SettledBodies::default();
        for _ in 0..20 {
            contacts.advance(&mut fragments, &world, STEP);
            let mut extra = vec![];
            let next = apply_into(
                &mut contacts.impacts,
                &mut world,
                &mut fragments,
                &mut jobs,
                Some(&mut extra),
            );
            if !next.is_empty() {
                assert_eq!(next, [ceiling]);
                assert_eq!(count(&extra), 1);
                assert_eq!(jobs.ledger.retained_cells, 3);
                assert!(jobs.ledger.unallocated_j() >= 0.);
                return;
            }
            jobs.finish(&mut fragments);
        }
        panic!(
            "second impact did not break the snow support: {:?}",
            jobs.ledger
        );
    }

    #[test]
    fn debris_colliding_with_another_object_can_break_its_native_bonds() {
        let floor_cell = Cell {
            x: -123,
            y: 520,
            z: 18,
        };
        let mut world = floor(floor_cell, Material::Stone);
        let mut beam = block(
            Cell {
                y: floor_cell.y + 1,
                ..floor_cell
            },
            [8, 3, 4],
            Material::Wood,
        );
        let mut contacts = SettledBodies::default();
        let mut fractures = fracture::Fractures::default();
        for _ in 0..30 {
            contacts.advance(std::slice::from_mut(&mut beam), &world, STEP);
        }
        assert!(beam.resting);
        let mut boulder = block(
            Cell {
                y: floor_cell.y + 20,
                ..floor_cell
            },
            [9, 7, 6],
            Material::Stone,
        );
        boulder.velocity = Vec3::new(0.4, -22., 0.15);
        let beam_id = beam.id;
        let mut bodies = vec![beam, boulder];
        let native_cells = count(&bodies);
        let mut beam_broken_at_contact = false;
        for _ in 0..12 {
            contacts.advance(&mut bodies, &world, STEP);
            apply(
                &mut contacts.impacts,
                &mut world,
                &mut bodies,
                &mut fractures,
            );
            if bodies
                .iter()
                .any(|b| b.id == beam_id && !b.cracks.is_empty())
            {
                beam_broken_at_contact = true;
            }
            fractures.finish(&mut bodies);
        }
        assert!(beam_broken_at_contact);
        assert!(fractures.ledger.faces > 0 && fractures.ledger.bond_j > 0.);
        assert!(fractures.ledger.unallocated_j() >= -1e-6 * fractures.ledger.input_j);
        assert_eq!(count(&bodies), native_cells);
    }
}
