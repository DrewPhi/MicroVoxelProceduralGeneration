//! Detached aircraft parts and native chips. Save their physical state,
//! never a GPU buffer or a pointer into a previous frame's contact cache.
use super::*;
use crate::aircraft::checkpoint::Field;
use crate::spillway::checkpoint::check;
use std::io::Result;

const VERSION: &[u8; 8] = b"FVDEBR01";
const MAX_PIECES: usize = 4096;
const MAX_CELLS: usize = 2_000_000;

impl Scene {
    pub(crate) fn write_scene(&self, world: &World, out: &mut Vec<u8>) -> Result<()> {
        check(
            self.bodies.len() <= MAX_PIECES && self.support_cuts.as_ref().is_none_or(Vec::is_empty),
        )?;
        let mut budget = MAX_CELLS;
        for source in self.bodies.iter().filter_map(|b| b.source.as_ref()) {
            source.reserve_fragment(&mut budget)?;
        }
        out.extend(VERSION);
        self.support_cuts.is_some().write_field(out);
        self.supports_current(world).write_field(out);
        (self.removed_cells as u64).write_field(out);
        (self.bodies.len() as u32).write_field(out);
        for part in &self.bodies {
            part.pose.center.write_field(out);
            part.pose.orientation.write_field(out);
            part.velocity.write_field(out);
            part.angular.write_field(out);
            part.sleep.write_field(out);
            part.clock.write_field(out);
            part.shape.mass.write_field(out);
            part.shape.size.write_field(out);
            part.shape.center.write_field(out);
            part.shape.pressure_centers.write_field(out);
            part.source.is_some().write_field(out);
            if let Some(source) = &part.source {
                source.write_fragment(out);
            } else {
                check(
                    part.shape.vertices.len() == 36
                        && part.shape.size == Vec3::splat(part.shape.size.x),
                )?;
                part.shape.vertices[0].color.write_field(out);
            }
        }
        Ok(())
    }

    pub(crate) fn read_scene(src: &mut &[u8], world: &World) -> Result<Self> {
        *src = src
            .strip_prefix(VERSION)
            .ok_or(std::io::ErrorKind::InvalidData)?;
        let mut scene = if bool::read_field(src)? {
            Self::interactive()
        } else {
            Self::default()
        };
        if bool::read_field(src)? {
            scene.last_source = Some((world.revision(), world.edit_cursor()));
        }
        let removed = u64::read_field(src)?;
        check(removed <= 1 << 48)?;
        scene.removed_cells =
            usize::try_from(removed).map_err(|_| std::io::ErrorKind::InvalidData)?;
        let n = u32::read_field(src)? as usize;
        check(n <= MAX_PIECES)?;
        let mut budget = MAX_CELLS;
        for _ in 0..n {
            let pose = Pose {
                center: Field::read_field(src)?,
                orientation: Field::read_field(src)?,
            };
            let velocity = Vec3::read_field(src)?;
            let angular = Vec3::read_field(src)?;
            let sleep = f32::read_field(src)?;
            let clock = f32::read_field(src)?;
            let mass = f32::read_field(src)?;
            let size = Vec3::read_field(src)?;
            let center = Vec3::read_field(src)?;
            let pressure = <[Vec3; 6]>::read_field(src)?;
            check(pressure.iter().all(|p| p.abs().max_element() < 100.))?;
            let structural = bool::read_field(src)?;
            // Structural mass must also equal the rebuilt native model
            // below. Preserve the legacy ceiling for free voxel chips.
            let maximum = if structural { crate::aircraft_model::sr71::MASS } else { 10000. };
            check(
                pose.center.abs().max_element() < 1e10
                    && pose.orientation.is_normalized()
                    && velocity.abs().max_element() < 1e6
                    && angular.abs().max_element() < 1e6
                    && (0. ..=2.).contains(&sleep)
                    && (0. ..=1.).contains(&clock)
                    && (1e-10..=maximum).contains(&mass)
                    && size.min_element() > 0.
                    && size.max_element() < 100.,
            )?;
            let mut part = if structural {
                crate::aircraft_damage::FragmentStructure::read_fragment(src, &mut budget)?
            } else {
                let color = Field::read_field(src)?;
                check(size.x >= 1e-6 && size.x <= 1.)?;
                Fragment::voxel(pose, velocity, angular, size.x, mass, color)
            };
            check(
                part.shape.mass == mass
                    && part.shape.size == size
                    && part.shape.center == center
                    && part.shape.inverse_inertia.is_finite(),
            )?;
            // Floating-point sums over exposed faces can depend on vertex
            // enumeration. Keep the original pressure arms exactly.
            Arc::get_mut(&mut part.shape).unwrap().pressure_centers = pressure;
            part.pose = pose;
            part.velocity = velocity;
            part.angular = angular;
            part.sleep = sleep;
            part.clock = clock;
            scene.bodies.push(part);
        }
        Ok(scene)
    }
}
