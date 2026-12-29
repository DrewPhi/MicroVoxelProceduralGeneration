//! Water loads for articulated voxel parts, caudal swimming and wading.
//! SI units. Positive X points forward. Gravity is a separate external load.
//! The terrain owns liquid occupancy. Currents are prescribed and read only.
use crate::{Cell, Material, Part, Pose, Terrain, V};
use frontier_physics::{Mass, GRAVITY};

mod ford;
pub use ford::{ford_demo, ford_height};
mod bank;
pub use bank::{Shoreline, Support};
mod interaction;
mod koi;
pub use interaction::{Hydrodynamics, WaterReaction};
mod paddle;
pub use koi::{demo, demo_rig, rig, Pond, Swimmer};
pub(crate) use paddle::Paddling;
pub use paddle::{shore_demo, shore_height, Paddler};
#[cfg(test)]
mod crossing;
#[cfg(test)]
mod tests;

/// Density in kg/m³ and incident water velocity in world m/s.
#[derive(Clone, Copy, Debug)]
pub struct Water {
    pub density: f64,
    pub current: V,
}

impl Default for Water {
    fn default() -> Self {
        Self {
            density: 1000.,
            current: V::ZERO,
        }
    }
}

/// Resultant water load about the origin of the supplied part. Includes
/// hydrostatic pressure and resistive drag. Does not include gravity.
#[derive(Default, Clone, Copy, Debug)]
pub struct WaterLoad {
    pub volume: f64,
    pub force: V,
    pub torque: V,
    /// First moment of immersed volume relative to part origin, in m⁴.
    pub first_moment: V,
}

/// Opposite water impulse at the submerged centroid of one link, in N s.
/// Feed only `dynamic` to a wake model that already solves hydrostatics.
/// The remaining couple about `at` is in N m s, in world axes.
#[derive(Clone, Copy, Debug)]
pub struct Reaction {
    pub part: usize,
    pub at: V,
    pub dynamic: V,
    pub pressure: V,
    pub couple: V,
}
impl Reaction {
    pub fn impulse(self) -> V {
        self.dynamic + self.pressure
    }
    pub fn angular_about(self, origin: V) -> V {
        (self.at - origin).cross(self.impulse()) + self.couple
    }
}
impl WaterLoad {
    fn reaction(self, part: usize, origin: V, water: Water) -> Option<Reaction> {
        let at = self.buoyancy_center(origin)?;
        let pressure = -V::Y * (water.density * GRAVITY as f64 * self.volume);
        let dynamic = -self.force - pressure;
        Some(Reaction {
            part,
            at,
            dynamic: dynamic * crate::TICK,
            pressure: pressure * crate::TICK,
            couple: ((at - origin).cross(self.force) - self.torque) * crate::TICK,
        })
    }
    /// World-space centre of buoyancy, or None when dry.
    pub fn buoyancy_center(self, origin: V) -> Option<V> {
        (self.volume > 0.).then(|| origin + self.first_moment / self.volume)
    }
}

/// Displacement and mass model, built once per static set of local cells.
/// Rebuild when a part loses or gains voxels.
#[derive(Clone, Copy, Debug)]
pub struct Hull {
    pub mass: Mass,
    pub volume: f64,
    pitch: f64,
    drag_area: V,
}

impl Hull {
    /// `cd` is the dimensionless drag coefficient along each local axis.
    /// The mean projected area per sample is cell volume / part extent
    /// along that axis. This avoids multiplying drag by hull thickness.
    pub fn new(part: &Part, pitch: f64, cd: V) -> Result<Self, &'static str> {
        if part.cells.is_empty()
            || !(part.density.is_finite()
                && part.density > 0.
                && pitch.is_finite()
                && pitch > 0.
                && cd.is_finite()
                && cd.min_element() >= 0.)
        {
            return Err("invalid hull");
        }
        let edge = V::splat(pitch);
        let mut lower = V::splat(f64::INFINITY);
        let mut upper = -lower;
        let mut mass = Mass::point(0., V::ZERO);
        for cell in &part.cells {
            if !cell.center.is_finite() {
                return Err("invalid hull geometry");
            }
            lower = lower.min(cell.center);
            upper = upper.max(cell.center);
            mass = mass.join(Mass::block(part.density, cell.center, edge));
        }
        let volume = part.cells.len() as f64 * pitch.powi(3);
        Ok(Self {
            mass,
            volume,
            pitch,
            drag_area: interaction::Surface::area(cd, pitch, lower, upper),
        })
    }

    /// Sample liquid at the current pose. Velocity is that of the part
    /// origin. Angular velocity is in radians/sec about world-space axes.
    pub fn load(
        &self,
        terrain: &impl Terrain,
        water: Water,
        part: &Part,
        pose: Pose,
        velocity: V,
        spin: V,
    ) -> WaterLoad {
        interaction::Surface {
            pitch: self.pitch,
            drag_area: self.drag_area,
            mass_per_cell: self.mass.kg / part.cells.len() as f64,
        }
        .load(
            terrain,
            water,
            pose,
            velocity,
            spin,
            part.cells.iter().map(|b| b.center),
            |_| {},
        )
    }
}

/// Integrate intersection volume and first moment against actual water
/// cells, including disconnected pools, overhangs and negative coordinates.
/// A rotated material voxel uses an equal-volume world-axis-aligned cube
/// about its transformed centre. This is exact for grid-aligned parts.
/// Unlike a centre test, an interface crossing changes the load gradually.
fn immersed(
    terrain: &impl Terrain,
    p: V,
    edge: f64,
    mut visit: impl FnMut(Cell, V, f64),
) -> (f64, V) {
    let grid = terrain.grid();
    let s = grid.size_m();
    let half = V::splat(edge * 0.5);
    let lo = p - half;
    let hi = p + half;
    let Some(a) = grid.checked_cell(lo.to_array()) else {
        return (0., V::ZERO);
    };
    let Some(b) = grid.checked_cell(hi.to_array()) else {
        return (0., V::ZERO);
    };
    let mut volume = 0.;
    let mut moment = V::ZERO;
    for y in a.y..=b.y {
        for x in a.x..=b.x {
            for z in a.z..=b.z {
                let min = V::new(x as f64, y as f64, z as f64) * s;
                let u = lo.max(min);
                let v = hi.min(min + V::splat(s));
                let dv = (v - u).element_product();
                if dv <= 0. || terrain.material(Cell { x, y, z }) != Material::Water {
                    continue;
                }
                volume += dv;
                let corners = (u - p) + (v - p);
                moment += corners * (0.5 * dv);
                visit(Cell { x, y, z }, corners * 0.5, dv);
            }
        }
    }
    (volume, moment)
}
