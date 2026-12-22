//! Bank contact in the editable-hull trial. Use the same native ray traversal,
//! angular chord bound and terrain material policy as detached rigid bodies.
use super::*;
use crate::{destruction::Pose, falling_body::rigid_rotation};
use frontier_world::World;
use glam::DMat3;
use physics::contact::{Exchange, Site};

#[derive(Default)]
pub(super) struct Bank {
    cells: crate::collision_cache::CollisionCache,
    terrain: Option<World>,
    clear_centers: Vec<DVec3>,
    pub(super) contacts: u64,
}

impl Bank {
    fn sweep(
        &mut self,
        world: &World,
        before: Pose,
        after: Pose,
        segments: usize,
        arms: &[Vec3],
        shift: Vec3,
    ) -> Option<crate::destruction::Contact> {
        // blocking_material reads the terrain and wood, never fluid edits.
        // Keep the same snapshot through fluid-only revisions.
        if self
            .terrain
            .as_ref()
            .is_none_or(|old| !world.shares_terrain_edits(old) || !world.shares_source_lineage(old))
        {
            self.terrain = Some(world.clone());
            self.clear_centers.clear();
            self.cells = Default::default();
        }
        let mut sample = self.cells.begin(self.terrain.as_ref().unwrap());
        let probes = arms.iter().map(|&arm| (0, arm + shift));
        if segments != 1 || frontier_world::voxel_size() != f64::from(E) {
            return rigid_rotation::sweep_arc(before, after, segments, probes, sample);
        }

        // A short chord wholly inside a previously sampled empty cell is
        // clear by convexity. Each certificate is independent of probe
        // identity, so changing hull geometry or COM needs no invalidation.
        // Boundary ties and all uncertain chords use the regular traversal.
        self.clear_centers.resize(arms.len(), DVec3::INFINITY);
        let half = 0.5 * f64::from(E) - 1e-8;
        let mut earliest: Option<crate::destruction::Contact> = None;
        for ((node, local), center) in probes.zip(&mut self.clear_centers) {
            let lo = before.center + (before.orientation * local).as_dvec3();
            let hi = after.center + (after.orientation * local).as_dvec3();
            if (lo - *center).abs().max((hi - *center).abs()).max_element() < half {
                continue;
            }
            let hit = crate::destruction::sweep_segment(lo, hi, node, local, |cell| {
                let material = sample(cell);
                if material.is_none() {
                    let xyz = DVec3::new(cell.x as f64, cell.y as f64, cell.z as f64);
                    if xyz.abs().max_element() < (1u64 << 50) as f64 {
                        *center = (xyz + 0.5) * f64::from(E);
                    }
                }
                material
            });
            if let Some(hit) = hit {
                if earliest.is_none_or(|e| hit.fraction < e.fraction) {
                    earliest = Some(hit);
                    if hit.fraction == 0. {
                        break;
                    }
                }
            }
        }
        earliest
    }
}

impl Boat {
    pub fn launch_beach(&mut self, world: &World) -> crate::Result<()> {
        if !self.trial() {
            return Err("Beach launch needs the 6.4 trial".into());
        }
        // Search seaward along the sand fixture. Require at least 40 cm
        // of water around the entire launch, including the bow and stern.
        let start = DVec3::new(-1051., 0., -978.375);
        for distance in 6..=96 {
            let p = start - DVec3::Z * f64::from(distance);
            let c = Cell::from_meters(p.to_array());
            if (-29..=29).all(|z| {
                (-13..=13).all(|x| {
                    let col = world.column(c.x + x, c.z + z);
                    col.terrain_column()
                        .is_some_and(|b| b.visible_top == 0 && b.ground_top <= -7)
                        && col.material(-1) == Material::Water
                })
            }) {
                self.set_launch(p, Quat::IDENTITY);
                return Ok(());
            }
        }
        Err("No clear launch seaward of sand fixture".into())
    }

    pub(super) fn set_launch(&mut self, p: DVec3, rot: Quat) {
        self.start = p;
        self.center = p;
        self.start_rot = rot;
        self.rot = rot;
    }

    pub(super) fn bank_contact(&mut self, world: &World, before: Pose) {
        let after = Pose {
            center: self.center,
            orientation: self.rot,
        };
        let radius = self.shell.as_ref().map_or(2.1, |s| s.radius);
        let segments = rigid_rotation::arc_segments(before.orientation, after.orientation, radius);
        let shift = self.hull.dry.center.as_vec3() - self.hull.com;
        let Some(hit) =
            self.bank
                .sweep(world, before, after, segments, &self.hull.solid_arms, shift)
        else {
            return;
        };
        self.bank.contacts += 1;
        self.center =
            before.center.lerp(after.center, hit.fraction) + hit.normal.as_dvec3() * 0.001;
        self.rot = before
            .orientation
            .slerp(after.orientation, hit.fraction as f32)
            .normalize();
        let rotation = DMat3::from_quat(self.rot.as_dquat());
        let inverse = rotation * self.hull.rigid.inverse * rotation.transpose();
        // Preserve world angular momentum on rewind.
        let momentum =
            after.orientation.as_dquat() * (self.hull.rigid.tensor * self.omega.as_dvec3());
        let arm = rotation * hit.local.as_dvec3();
        let site = Site {
            arm,
            velocity: self.vel.as_dvec3() + (inverse * momentum).cross(arm),
            inverse_mass: 1. / f64::from(self.hull.mass),
            inverse_inertia: inverse,
        };
        let j = Exchange::solve(site, Site::FIXED, hit.normal.as_dvec3(), 0., 0.48).impulse;
        self.vel += (site.inverse_mass * j).as_vec3();
        self.omega = (self.hull.rigid.inverse * (rotation.transpose() * (momentum + arm.cross(j))))
            .as_vec3();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hull_cannot_tunnel_through_one_cell_wall_and_edits_invalidate_hits() {
        let mut world = World::new(7);
        let origin = DVec3::new(0., 100., 0.);
        let mut boat = Boat::configured(false, true).0;
        let before = Pose {
            center: origin,
            orientation: Quat::IDENTITY,
        };
        let wall =
            |m| (-14..=14).flat_map(move |x| (1584..=1616).map(move |y| (Cell { x, y, z: 32 }, m)));
        for (material, expected) in [(Material::Air, 0), (Material::Stone, 1), (Material::Air, 1)] {
            world.set_batch(wall(material));
            boat.center = origin + DVec3::Z * 3.;
            boat.rot = Quat::IDENTITY;
            boat.vel = Vec3::Z * 4.;
            boat.omega = Vec3::ZERO;
            boat.bank_contact(&world, before);
            assert_eq!(boat.bank.contacts, expected);
            if material == Material::Stone {
                assert!(boat.center.z < 0.75 && boat.vel.z < 4.);
            } else {
                assert_eq!(boat.center.z, 3.);
            }
        }
    }
    #[test]
    fn eroded_sand_launch_reaches_land() {
        use frontier_world::{FbmParams, FbmRecipe, FbmTerrain};
        let terrain = FbmTerrain::new(
            7,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )
        .unwrap()
        .with_native_detail();
        let world = World::from_fbm_terrain(terrain);
        let mut boat = Boat::configured(false, true).0;
        boat.launch_beach(&world).unwrap();
        let mut ocean = crate::ocean::Ocean::default();
        for _ in 0..1800 {
            ocean.advance(boat.center, 7, 1. / 30., |_| glam::Vec2::ZERO);
            boat.advance_in(&ocean.field, Vec3::ZERO, 1. / 30., [1., 1.], Some(&world));
            if boat.bank.contacts > 0 {
                break;
            }
        }
        eprintln!(
            "Sand start {:?} contact {:?} {}",
            boat.start,
            boat.center,
            boat.summary()
        );
        assert!(boat.bank.contacts > 0 && boat.center.z > boat.start.z + 1.);
    }
}
