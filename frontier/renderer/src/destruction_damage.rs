//! Material response to blunt terrain impacts. The host controls traversal,
//! native ownership, work accounting and transfer to detached bodies.
use super::{toughness, Material};

pub(crate) trait TerrainDamage {
    /// Fraction of dissipated impact energy available for terrain damage
    /// and ejecta, in [0, 1]. The host rejects invalid fractions.
    fn coupling(struck: Material) -> f32;

    /// Work in joules to remove one blocking native cell. Support counts
    /// remaining solid face neighbors, excluding cells already taken.
    /// Only finite positive costs can release a cell.
    fn fracture_j(material: Material, volume_m3: f32, support: u8) -> f32;

    /// Optional cheap admission threshold, evaluated before sampling terrain.
    /// A policy without a useful lower bound should leave this at zero.
    fn threshold_j(_struck: Material, _volume_m3: f32) -> f32 {
        0.
    }
}

/// Earth material response for moving terrain, aircraft and wreckage contacts.
pub(crate) struct NativeDamage;

impl TerrainDamage for NativeDamage {
    fn coupling(struck: Material) -> f32 {
        match struck {
            Material::Snow | Material::Sand => 0.33,
            Material::Grass | Material::Soil => 0.21,
            _ => 0.055,
        }
    }

    fn fracture_j(material: Material, volume_m3: f32, support: u8) -> f32 {
        toughness(material) * volume_m3 * (0.7 + 0.10 * f32::from(support))
    }

    fn threshold_j(struck: Material, volume_m3: f32) -> f32 {
        // An exposed voxel costs less than bulk crush. The classic physics
        // path keeps its original full-price admission check.
        let minimum = if crate::physics::enabled() { 0.7 } else { 1. };
        toughness(struck) * volume_m3 * minimum
    }
}
