//! Bounded radial demolition for authored and generated worlds. Split the
//! charge volume into octants, retaining each face-connected piece. The
//! ordinary structural solver owns all material outside the charge.
use super::{
    offset, Cell, DetachedVoxelBody, Material, ReleasedBody, Result, Session, Update, World,
};
use frontier_world::{mechanics::density, vegetation::PlantVoxel, voxel_size};
use glam::DVec3;
use serde_json::json;
use std::collections::BTreeMap;

pub(super) fn validate(radius: u32, impulse_ns: f64) -> Result<()> {
    if !(1..=24).contains(&radius) || !(0.0..=1e6).contains(&impulse_ns) {
        return Err("blast requires 1..24 cells and 0..1000000 N·s".into());
    }
    Ok(())
}

impl Session {
    /// `at` is in project-local cells. The impulse budget is distributed
    /// by mass among radial cell impulses, limited to 20 m/s per cell.
    /// Their resultant acts through the common origin, conserving their
    /// total linear and angular momentum on each intact rigid fragment.
    pub fn blast(
        &self,
        world: &mut World,
        at: [i64; 3],
        radius: u32,
        impulse_ns: f64,
    ) -> Result<Update> {
        validate(radius, impulse_ns)?;
        let center = offset(self.origin, at)?;
        let origin = DVec3::from_array(center.center_m());
        let mut pending = BTreeMap::new();
        let mut mass = 0.;
        let r = i64::from(radius);
        for x in -r..=r {
            for z in -r..=r {
                let remain = r * r - x * x - z * z;
                if remain < 0 {
                    continue;
                }
                let column = world.column(center.x + x, center.z + z);
                let h = remain.isqrt();
                for y in -h..=h {
                    let cell = Cell {
                        x: center.x + x,
                        y: center.y + y,
                        z: center.z + z,
                    };
                    if self.reserved_water_endpoint(cell) || self.reserved_mechanism(cell) {
                        return Err(format!("reserved simulation cell at {cell:?}"));
                    }
                    let material = column.canonical_material_without_fluid(cell.y);
                    if !material.is_blocking() {
                        continue;
                    }
                    let kg = density(material) * voxel_size().powi(3);
                    mass += kg;
                    let sector = (x >= 0, y >= 0, z >= 0);
                    pending.insert(cell, (material, sector, kg));
                }
            }
        }

        let cut: Vec<_> = pending.keys().copied().collect();
        let speed = if mass > 0. {
            (impulse_ns / mass).min(20.)
        } else {
            0.
        };
        let mut bodies = Vec::new();
        let mut impulses = Vec::new();
        while let Some((&pivot, &(_, sector, _))) = pending.first_key_value() {
            if bodies.len() >= 128 {
                // Reject before mutation. Never coalesce disconnected parts.
                return Err("blast exceeds 128 disconnected charge fragments".into());
            }
            let mut queue = vec![pivot];
            let mut voxels = Vec::new();
            let mut impulse = DVec3::ZERO;
            while let Some(cell) = queue.pop() {
                let Some(&(material, side, kg)) = pending.get(&cell) else {
                    continue;
                };
                if side != sector {
                    continue;
                }
                pending.remove(&cell);
                let delta = DVec3::from_array(cell.center_m()) - origin;
                impulse += delta.normalize_or_zero() * (speed * kg);
                voxels.push(PlantVoxel {
                    cell,
                    material,
                    color: material.color(),
                });
                for d in [-1, 1] {
                    queue.push(Cell {
                        x: cell.x + d,
                        ..cell
                    });
                    queue.push(Cell {
                        y: cell.y + d,
                        ..cell
                    });
                    queue.push(Cell {
                        z: cell.z + d,
                        ..cell
                    });
                }
            }
            impulses.push((origin.to_array(), impulse.to_array()));
            bodies.push(DetachedVoxelBody {
                pivot,
                voxels,
                module: None,
            });
        }
        world.set_batch(cut.iter().map(|&c| (c, Material::Air)));
        let (rocks, plants) = world.excavate_loaded(&cut);
        let events = vec![json!({
            "tick":self.completed_ticks(), "blast":at, "cells":cut.len(),
            "ejected_kg":mass, "ejected_fragments":bodies.len(),
            "cell_launch_speed_m_s":speed, "released":rocks.len()+plants.len()
        })];
        let bodies = bodies
            .into_iter()
            .chain(plants)
            .map(ReleasedBody::from)
            .chain(rocks.into_iter().map(ReleasedBody::from))
            .collect();
        Ok(Update {
            events,
            bodies,
            impulses,
        })
    }
}

#[test]
fn blast_conserves_authored_voxels_and_releases_the_roof() {
    let project =
        super::Project::read(include_bytes!("../../examples/destruction.json").as_slice()).unwrap();
    let mut world = World::empty(project.seed)
        .with_vegetation()
        .with_module_flora(true);
    assert!(!world.vegetation_enabled());
    let mut session = project.mount(&mut world).unwrap();
    let at = |y| Cell { x: 0, y, z: 0 };
    assert_eq!(world.material(at(-3)), Material::Air);
    assert_eq!(world.blocking_material(at(14)), Material::Wood);
    let before = world.terrain_edits().len();
    assert!(session.blast(&mut world, [0, 14, 0], 25, 650.).is_err());
    assert_eq!(world.terrain_edits().len(), before);
    for _ in 0..120 {
        assert!(session.step(&mut world).unwrap().bodies.is_empty());
    }
    let update = session.step(&mut world).unwrap();
    assert_eq!(update.impulses.len(), 8);
    assert!(update
        .impulses
        .iter()
        .all(|(_, j)| DVec3::from_array(*j).length() > 0.));
    assert!(update.bodies.len() > update.impulses.len());
    assert_eq!(world.material(at(-1)), Material::Stone);
    assert_eq!(world.material(at(14)), Material::Air);
    assert_eq!(world.material(at(31)), Material::Air);
    let live = world
        .terrain_edits()
        .filter(|(_, m)| m.is_blocking())
        .count();
    let detached = update.bodies.iter().map(|b| b.voxels.len()).sum::<usize>();
    assert_eq!(live + detached, before);
}
