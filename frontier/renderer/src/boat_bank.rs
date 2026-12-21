//! Bank contact in the editable-hull trial. Use the same native ray traversal,
//! angular chord bound and terrain material policy as detached rigid bodies.
use super::*;
use crate::{
    destruction::{CollisionCells, Pose},
    falling_body::rigid_rotation,
};
use frontier_world::World;
use glam::DMat3;
use physics::contact::{Exchange, Site};

#[derive(Default)]
pub(super) struct Bank {
    cells: CollisionCells,
    revision: Option<u64>,
    pub(super) contacts: u64,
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
        if self.bank.revision != Some(world.revision()) {
            self.bank.cells.invalidate();
            self.bank.revision = Some(world.revision());
        }
        let after = Pose {
            center: self.center,
            orientation: self.rot,
        };
        let segments = rigid_rotation::arc_segments(before.orientation, after.orientation, 2.1);
        let shift = self.hull.dry.center.as_vec3() - self.hull.com;
        let probes = self
            .hull
            .samples
            .iter()
            .filter(|s| s.solid)
            .map(|s| (0, s.arm + shift));
        let Some(hit) = rigid_rotation::sweep_arc(before, after, segments, probes, |c| {
            self.bank
                .cells
                .blocking_with(c, |p| world.blocking_material(p))
        }) else {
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
