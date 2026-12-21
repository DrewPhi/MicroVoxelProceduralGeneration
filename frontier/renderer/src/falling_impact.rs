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
    pub joint_j: f64,
    pub recoil_j: f64,
}

impl CollisionLedger {
    pub(crate) fn unallocated_j(&self) -> f64 {
        self.input_j - self.crush_j - self.bond_j - self.excavation_j - self.joint_j - self.recoil_j
    }
}

pub(crate) struct CollisionWork {
    mover: BodySite,
    surface: Surface,
    impulse: Vec3,
    duration: f32,
    joules: f32,
    span: f32,
}

impl CollisionWork {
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
            duration: (voxel_size() as f32 * 0.18 / closing_speed).clamp(0.0012, 0.018),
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
pub(crate) fn apply(
    impacts: &mut Vec<CollisionWork>,
    world: &mut World,
    bodies: &mut [FallingBody],
    fractures: &mut fracture::Fractures,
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
            if material == frontier_world::Material::Stone {
                let crush = destruction::toughness(material) * voxel_size().powi(3) as f32;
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
        let mut mover_work = impact.joules * 0.5;
        break_at(impact.mover, impact.impulse, &mut mover_work);
        match impact.surface {
            Surface::Body(other) => {
                let mut target_work = impact.joules * 0.5;
                break_at(other, -impact.impulse, &mut target_work);
            }
            Surface::Terrain(contact) => {
                if world.blocking_material(contact.hit.cell) == contact.hit.material {
                    let (count, spent) = destruction::excavate_accounted(
                        world,
                        destruction::Impact {
                            contact,
                            impulse: impact.impulse,
                            energy: impact.joules * 0.5,
                        },
                        impact.span,
                        |cell| cuts.push(cell),
                    );
                    fractures.ledger.exported_cells += count as u64;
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
