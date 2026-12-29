//! Apply distributed water loads to an articulated scene, with an optional
//! per-water-cell stream of the equal and opposite impulses.
use super::{immersed, Cell, Pose, Terrain, Water, WaterLoad, GRAVITY, V};
use crate::{
    articulation::{Handle, Scene},
    TICK,
};
use std::collections::BTreeMap;

/// Reaction on the fluid, in world axes, for one intersection of a material
/// voxel and a water voxel. Impulses are integrated over one creature tick.
/// Pressure includes static displacement. A wake solver that already handles
/// hydrostatics can take drag and its couple separately.
#[derive(Clone, Copy, Debug)]
pub struct WaterReaction {
    pub part: usize,
    pub cell: Cell,
    /// Centroid of this submerged piece, metres.
    pub at: V,
    /// Displaced volume in cubic metres.
    pub volume: f64,
    pub pressure_impulse: V,
    pub drag_impulse: V,
    /// Angular impulse about `at`. Drag acts through the material cell's
    /// centre, which can lie outside the submerged piece.
    pub couple: V,
}
impl WaterReaction {
    pub fn impulse(self) -> V {
        self.pressure_impulse + self.drag_impulse
    }
    pub fn angular_about(self, origin: V) -> V {
        (self.at - origin).cross(self.impulse()) + self.couple
    }
}

#[derive(Clone, Copy)]
pub(super) struct Surface {
    pub pitch: f64,
    pub drag_area: V,
    pub mass_per_cell: f64,
}

impl Surface {
    pub fn area(cd: V, pitch: f64, lower: V, upper: V) -> V {
        cd * pitch.powi(3) / (upper - lower + V::splat(pitch))
    }

    pub fn load(
        &self,
        terrain: &impl Terrain,
        water: Water,
        pose: Pose,
        velocity: V,
        spin: V,
        centers: impl Iterator<Item = V>,
        mut react: impl FnMut(WaterReaction),
    ) -> WaterLoad {
        let mut out = WaterLoad::default();
        let inv = pose.orientation.inverse();
        let linear = inv * (velocity - water.current);
        let omega = inv * spin;
        let mut resistance = V::ZERO;
        let mut moment = V::ZERO;
        let volume = self.pitch.powi(3);
        let pressure = V::Y * (water.density * GRAVITY as f64);
        for center in centers {
            let r = pose.orientation * center;
            let p = pose.at + r;
            // Before coupling a light or fast fragment to the scene, limit
            // the resistive impulse on each axis to stopping one cell mass
            // relative to the water. Partial immersion scales this down again.
            // Pressure and gravity remain independent of this bound.
            let v = linear + omega.cross(center);
            let limit = v.abs() * (self.mass_per_cell / TICK);
            let f = (-0.5 * water.density * self.drag_area * v.abs() * v).clamp(-limit, limit);
            let (dv, offset) = immersed(terrain, p, self.pitch, |cell, delta, part_volume| {
                let drag_impulse = -(pose.orientation * f) * (part_volume / volume * TICK);
                react(WaterReaction {
                    part: 0,
                    cell,
                    at: p + delta,
                    volume: part_volume,
                    pressure_impulse: -pressure * (part_volume * TICK),
                    drag_impulse,
                    couple: -delta.cross(drag_impulse),
                });
            });
            if dv == 0. {
                continue;
            }
            out.volume += dv;
            out.first_moment += r * dv + offset;
            let drag = f * (dv / volume);
            resistance += drag;
            moment += center.cross(drag);
        }
        out.force = pressure * out.volume + pose.orientation * resistance;
        out.torque = out.first_moment.cross(pressure) + pose.orientation * moment;
        out
    }
}

/// Bind one instance to a single Scene. Register each rig or object once.
/// All its parts continue to receive independent loads after severing.
/// Re-registering a handle replaces its drag coefficients. The caller
/// supplies current water occupancy each tick and advances the scene.
#[derive(Default)]
pub struct Hydrodynamics {
    parts: BTreeMap<usize, (Surface, WaterLoad)>,
}
impl Hydrodynamics {
    /// Local drag coefficients along X, Y and Z. Geometry and masses are
    /// taken from the scene, including any per-item voxel pitch.
    pub fn register(&mut self, scene: &Scene, h: Handle, cd: V) -> Result<(), &'static str> {
        if !cd.is_finite() || cd.min_element() < 0. {
            return Err("invalid drag coefficient");
        }
        for i in h.indices() {
            let (pitch, centers) = scene.part_cells(i);
            let mass = scene.part_mass(i) / centers.len() as f64;
            let mut lower = V::splat(f64::INFINITY);
            let mut upper = -lower;
            for p in centers {
                lower = lower.min(p);
                upper = upper.max(p);
            }
            let shape = Surface {
                pitch,
                drag_area: Surface::area(cd, pitch, lower, upper),
                mass_per_cell: mass,
            };
            self.parts.insert(i, (shape, WaterLoad::default()));
        }
        Ok(())
    }

    pub fn unregister(&mut self, h: Handle) {
        for i in h.indices() {
            self.parts.remove(&i);
        }
    }

    /// Net load about the part's pre-step local origin, in world axes.
    pub fn load(&self, part: usize) -> Option<WaterLoad> {
        self.parts.get(&part).map(|(_, load)| *load)
    }

    /// Apply once before Scene::step. Returns the number of immersed parts.
    pub fn apply(&mut self, scene: &mut Scene, terrain: &impl Terrain, water: Water) -> usize {
        self.apply_with_reactions(scene, terrain, water, |_| {})
    }

    /// As apply, with a callback for every wet intersection. The caller
    /// owns fluid integration. Buffer the impulses when updating the same
    /// water provider, so every part samples the same incident fluid state.
    pub fn apply_with_reactions(
        &mut self,
        scene: &mut Scene,
        terrain: &impl Terrain,
        water: Water,
        react: impl FnMut(WaterReaction),
    ) -> usize {
        self.apply_with_currents(scene, terrain, |_, _| water, react)
    }

    /// Sample incident flow once per part at its current mass centre. A
    /// severed part can be far from the original root or in another basin.
    /// The two callbacks use the same global scene part indices.
    pub fn apply_with_currents(
        &mut self,
        scene: &mut Scene,
        terrain: &impl Terrain,
        mut current: impl FnMut(usize, V) -> Water,
        mut react: impl FnMut(WaterReaction),
    ) -> usize {
        let mut wet = 0;
        for (&i, (shape, load)) in &mut self.parts {
            let pose = scene.pose(i);
            let center = pose.at - scene.contact_site(i, pose.at).arm;
            let water = current(i, center);
            assert!(water.density.is_finite() && water.density > 0. && water.current.is_finite());
            *load = shape.load(
                terrain,
                water,
                pose,
                scene.point_velocity(i, pose.at),
                scene.spin(i),
                scene.part_cells(i).1,
                |sample| react(WaterReaction { part: i, ..sample }),
            );
            if load.volume > 0. {
                scene.apply_load(i, load.force, load.torque);
                wet += 1;
            }
        }
        wet
    }
}
