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
    fn dry_inside(self, p: DVec3) -> bool {
        self.surface
            .and_then(|s| s.dry_hull.as_ref())
            .is_some_and(|m| m.contains(p))
    }

    pub fn wet(self, c: Cell) -> bool {
        if self.surface.is_some_and(|s| s.dry_hull.is_some())
            && self.dry_inside(DVec3::from_array(c.center_m()))
        {
            return false;
        }
        self.exterior_wet(c)
    }

    fn exterior_wet(self, c: Cell) -> bool {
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
        let base = if stage != 0. {
            let [x, z] = crate::play_water::surface_flow(self.world, p, Some(stage)).velocity_mps;
            Vec3::new(x as f32, 0., z as f32)
        } else if let Some(s) = self.surface.filter(|s| {
            self.world.is_highlands() && s.ocean.field.limit() != 0
        }) {
            // Only unedited sea participates in the global wave field.
            // Local pressure perturbations enter once, below. Buoyancy
            // still uses the actual number of immersed native cells.
            let c = Cell::from_meters(p.to_array());
            if self.world.has_cell_override(c) {
                Vec3::ZERO
            } else {
                s.ocean.field.orbital(c.x, p.y, c.z)
            }
        } else {
            Vec3::ZERO
        };
        base + self
            .surface
            .filter(|_| crate::physics::enabled())
            .map_or(Vec3::ZERO, |s| s.wake_current(p, stage))
    }

    // Surface impacts can begin above the undisturbed head. An underwater
    // centroid instead needs the current of the layer containing that point.
    pub(crate) fn incident(self, p: DVec3, reach: f64) -> Vec3 {
        let c = Cell::from_meters(p.to_array());
        if self.world.is_highlands() {
            if let Some([head,lip,_]) = self.world.highlands_spring {
                if let Some(s) = self.surface.filter(|s| s.stream.cells.binary_search(&c).is_ok()) {
                    return s.stream.velocity(lip,c);
                }
                if let Some(basin) = &self.world.highlands_watershed {
                    if let Some([bottom, top]) = basin.water_span(c.x, c.z) {
                        let crest = c.y > top && self.surface.is_some_and(|s| s.occupancy(c) == Some(true));
                        if (bottom..=top).contains(&c.y) || crest {
                            return self.current(p, (top + 1) as f64 * voxel_size());
                        }
                    }
                } else if c.y>=lip.y-6 && c.y<=head.y+1 {
                    return self.current(p,(c.y+1) as f64*voxel_size());
                }
            }
            return self.current(p, 0.);
        }
        let Some(h) = self.world.column(c.x, c.z).terrain_column() else {
            return Vec3::ZERO;
        };
        let stage = h.visible_top as f64 * voxel_size();
        if h.visible_top <= h.ground_top || c.y < h.ground_top || p.y > stage + reach {
            return Vec3::ZERO;
        }
        self.current(p, stage)
    }

    /// At depth only buoyancy and drag matter. Do not walk the entire
    /// column or cross a solid shelf to obtain a stage for deep samples.
    pub fn liquid(self, p: DVec3) -> Option<Liquid> {
        let c = Cell::from_meters(p.to_array());
        // Use the actual contact position at rotated compartment walls.
        if self.dry_inside(p) || !self.exterior_wet(c) {
            return None;
        }
        let top = self.exposed(c, (0.125 / voxel_size()).ceil() as i64);
        let depth = top.map_or(0.125, |head| (head as f64 * voxel_size() - p.y) as f32);
        // A second, explicitly filled layer above a river has no
        // connection to its current. Only an actual crest may extend it.
        let crest = self.surface.and_then(|s| s.occupancy(c)) == Some(true);
        let velocity = self.incident(p, if crest { f64::INFINITY } else { 0. });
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
    let feet = eye.y - crate::walking::EYE_HEIGHT;
    if world.is_empty_source() {
        // Authored tanks have no analytic ocean or wake field. The moving
        // player and debris use the same connected native water occupancy.
        return FootWater {
            surface: crate::play_water::surface(world, eye, feet),
            ..Default::default()
        };
    }
    let Some(water) = water else {
        return FootWater::default();
    };
    if water
        .motion
        .dry_hull
        .as_ref()
        .is_some_and(|m| m.contains(eye.with_y(feet + voxel_size() * 0.5)))
    {
        return FootWater::default();
    }
    if world.is_highlands() && crate::physics::enabled() {
        if let Some((head, current)) = water.voxels.foot_flow(eye, feet) {
            return FootWater { surface: Some(head), wake_stage: Some(head), current };
        }
        // A player can stand below an arch or in a narrow wet crevice.
        // Only follow the connected water touching the feet. No column
        // search above a fully immersed player is needed to compute drag.
        let query = Water { world, surface: Some(&water.motion) };
        let size = voxel_size();
        let cell = Cell::from_meters([eye.x, feet + 0.002, eye.z]);
        let upper = cell.y + (0.3 / size).ceil() as i64;
        let Some(start) = (cell.y - 1..=upper).find(|&y| query.wet(Cell { y, ..cell }))
            else { return FootWater::default(); };
        let end = Cell::from_meters(eye.to_array()).y + 2;
        let top = (start + 1..=end).find(|&y| !query.wet(Cell { y, ..cell }));
        let head = top.unwrap_or(end) as f64 * size;
        // The swimmer floats at the displaced head. Sample current and
        // inject momentum at the original layer so a crest does not feed
        // its own vertical offset back into the next wake survey.
        let stage = top.map_or(0., |_| water.motion.coupled_stage(world, eye, head).unwrap_or(head));
        let v = query.current(eye, stage);
        return FootWater {
            surface: Some(head),
            wake_stage: Some(stage),
            current: [f64::from(v.x), f64::from(v.z)],
        };
    }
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
            current: wake_stage.map_or([0.; 2], |stage| {
                let flow = Water {
                    world,
                    surface: Some(&water.motion),
                }
                .current(eye, stage);
                [f64::from(flow.x), f64::from(flow.z)]
            }),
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
    fn authored_water_needs_no_ocean_or_implicit_floor() {
        let mut world = World::empty(66);
        let eye = DVec3::new(0., crate::walking::EYE_HEIGHT - 1., 0.);
        assert!(character(&world, None, eye).surface.is_none());
        world.set_batch((-16..-4).map(|y| (Cell { x: 0, y, z: 0 }, Material::Water)));
        assert_eq!(character(&world, None, eye).surface, Some(-0.25));
        world.set(Cell { x: 0, y: -10, z: 0 }, Material::Stone);
        assert_eq!(character(&world, None, eye).surface, Some(-0.625));
    }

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
