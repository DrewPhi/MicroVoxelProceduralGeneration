//! One wet-cell query for physical loads. Column edits and the canonical
//! occupancy remain authoritative. A wave only changes its own surface band.
use crate::{
    physics::{liquid::Liquid, WATER},
    voxel_waves::Surface,
};
use frontier_world::{voxel_size, Cell, World};
use glam::{DVec3, Vec3};

#[derive(Clone, Copy)]
pub(crate) struct Water<'a> {
    pub world: &'a World,
    pub surface: Option<&'a Surface>,
}

impl Water<'_> {
    pub fn wet(self, c: Cell) -> bool {
        self.surface.map_or_else(
            || self.world.contains_water(c),
            |s| s.is_water(self.world, c),
        )
    }

    /// Head is exclusive. Solids above a cell prevent free-surface pressure.
    /// The optional cap bounds work when only a thin entry layer is needed.
    pub fn exposed(self, c: Cell, limit: i64) -> Option<i64> {
        if !self.wet(c) {
            return None;
        }
        for delta in 1..=limit {
            let above = Cell {
                y: c.y + delta,
                ..c
            };
            if !self.wet(above) {
                return (!self.world.blocking_material(above).is_blocking()).then_some(above.y);
            }
        }
        None
    }

    pub fn current(self, p: DVec3, stage: f64) -> Vec3 {
        if stage == 0. {
            return Vec3::ZERO;
        }
        let [x, z] = crate::play_water::surface_flow(self.world, p, Some(stage)).velocity_mps;
        Vec3::new(x as f32, 0., z as f32)
    }

    /// At depth only buoyancy and drag matter. Do not walk the entire
    /// column or cross a solid shelf to obtain a stage for deep samples.
    pub fn liquid(self, p: DVec3) -> Option<Liquid> {
        let c = Cell::from_meters(p.to_array());
        if !self.wet(c) {
            return None;
        }
        let top = self.exposed(c, (0.125 / voxel_size()).ceil() as i64);
        let depth = top.map_or(0.125, |head| (head as f64 * voxel_size() - p.y) as f32);
        let velocity = self
            .world
            .column(c.x, c.z)
            .terrain_column()
            .filter(|h| h.visible_top > h.ground_top && c.y >= h.ground_top && c.y < h.visible_top)
            .map_or(Vec3::ZERO, |h| {
                self.current(p, h.visible_top as f64 * voxel_size())
            });
        Some(Liquid {
            density: WATER,
            depth,
            velocity,
        })
    }
}

/// Contact and wake input share a single instantaneous sample. Keep
/// the undisplaced stage for the wake solver to avoid double counting.
#[derive(Default)]
pub(crate) struct FootWater {
    pub surface: Option<f64>,
    pub wake_stage: Option<f64>,
    pub current: [f64; 2],
}

pub(crate) fn character(
    world: &World,
    water: Option<&crate::play_water::Interactions>,
    eye: DVec3,
) -> FootWater {
    let Some(water) = water else {
        return FootWater::default();
    };
    let feet = eye.y - crate::walking::EYE_HEIGHT;
    let base = crate::play_water::surface(world, eye, feet);
    if crate::physics::enabled() {
        if let Some((head, current)) = water.voxels.foot_flow(eye, feet) {
            return FootWater {
                surface: Some(head),
                wake_stage: Some(head),
                current,
            };
        }
        let surface = water.motion.stage(eye, base);
        // An advancing crest can wet a previously dry beach cell.
        // Its undisplaced reference plane is sea level.
        let wake_stage = surface.map(|_| base.unwrap_or(0.));
        return FootWater {
            surface,
            wake_stage,
            current: crate::play_water::surface_flow(world, eye, wake_stage).velocity_mps,
        };
    }
    FootWater {
        surface: water
            .voxels
            .surface_at(eye, feet)
            .or_else(|| water.motion.stage(eye, base)),
        wake_stage: base,
        current: crate::play_water::surface_flow(world, eye, base).velocity_mps,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use frontier_world::Material;
    #[test]
    fn separated_layers_and_solid_lid() {
        let mut world = World::new(3);
        let c = Cell {
            x: -123,
            y: 900,
            z: -2,
        };
        let p = |y| Cell { y: c.y + y, ..c };
        world.set_fluid_occupancy([(c, true), (p(1), true), (p(4), true)]);
        let query = Water {
            world: &world,
            surface: None,
        };
        assert_eq!(query.exposed(c, 1), None);
        assert_eq!(query.exposed(c, 5), Some(c.y + 2));
        assert_eq!(query.exposed(p(4), 5), Some(c.y + 5));
        assert!(!query.wet(p(3)));
        world.set(p(2), Material::Stone);
        let query = Water {
            world: &world,
            surface: None,
        };
        assert_eq!(query.exposed(c, 5), None);
        assert!(query.liquid(DVec3::from_array(c.center_m())).unwrap().depth >= 0.125);
    }
}
