//! Shared native material properties. Distances in metres and masses in kg.
use crate::Material;

pub fn density(material: Material) -> f64 {
    match material {
        Material::Stone => 2650.,
        Material::Sand => 1600.,
        Material::Soil | Material::Grass => 1400.,
        Material::Ice => 917.,
        Material::Wood => 600.,
        Material::Snow => 220.,
        Material::Leaf | Material::Flower => 25.,
        Material::Water => 1000.,
        Material::Air => 0.,
    }
}

/// Effective compressive/tensile strength (Pa) of weathered joints, not the
/// pristine bulk material. Gameplay calibration independent of display detail.
pub fn joint_strength(m: Material) -> (f64, f64) {
    match m {
        Material::Stone => (18e6, 1.6e6),
        Material::Wood => (12e6, 6e6),
        Material::Ice => (4e6, 0.5e6),
        Material::Soil | Material::Grass => (0.55e6, 0.06e6),
        Material::Sand => (0.35e6, 0.01e6),
        Material::Snow => (0.12e6, 0.02e6),
        _ => (0., 0.),
    }
}

/// Uniform axial pressure plus bending about the axis perpendicular to
/// the load eccentricity. Each face contributes its own square-section
/// moment of area. Return the most overloaded contact for redistribution.
pub(crate) fn weakest(mass: f64, com: [f64; 2], feet: &[(crate::Cell, Material)]) -> Option<usize> {
    let (base, _) = feet.first()?;
    let n = feet.len() as f64;
    let edge = crate::voxel_size();
    let offset = |p: crate::Cell| [(p.x - base.x) as f64 * edge, (p.z - base.z) as f64 * edge];
    let mut center = [0.; 2];
    for &(p, _) in feet {
        let d = offset(p);
        center[0] += d[0] / n;
        center[1] += d[1] / n;
    }
    let x = com[0] - center[0];
    let z = com[1] - center[1];
    let arm = x.hypot(z);
    let (u, v) = if arm > 1e-9 {
        (x / arm, z / arm)
    } else {
        (1., 0.)
    };
    let along = |p| {
        let d = offset(p);
        u * (d[0] - center[0]) + v * (d[1] - center[1])
    };
    let area = edge * edge;
    let inertia = area
        * feet
            .iter()
            .map(|&(p, _)| along(p).powi(2) + area / 12.)
            .sum::<f64>();
    let weight = mass * 9.80665;
    let bending = weight * arm / inertia;
    let radius = edge * (u.abs() + v.abs()) * 0.5;
    let mut worst = 1.;
    let mut failed = None;
    for (i, &(p, m)) in feet.iter().enumerate() {
        let pressure = weight / (n * area) + bending * along(p);
        let (compression, tension) = joint_strength(m);
        let ratio = ((pressure + bending * radius) / compression)
            .max((-pressure + bending * radius) / tension);
        if ratio > worst {
            worst = ratio;
            failed = Some(i);
        }
    }
    failed
}
