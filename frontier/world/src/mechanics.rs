//! Shared native material properties. Distances in metres and masses in kg.
use crate::Material;

pub const fn density(material: Material) -> f64 {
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

/// Work density (J/m³) required to crush a volume under a blunt impact.
/// Fracture along individual joints uses the face rating instead.
pub fn toughness(material: Material) -> f32 {
    match material {
        Material::Snow => 38_000.,
        Material::Ice => 180_000.,
        Material::Sand => 108_000.,
        Material::Grass | Material::Soil => 194_000.,
        Material::Wood => 1_800_000.,
        Material::Stone => 12_000_000.,
        _ => f32::INFINITY,
    }
}

/// Breaking load (N) for one 62.5 mm face in the authored sRGB palette.
/// Tools and cross-material native joints take the weaker face rating.
pub fn face_load(pigment: [u8; 3]) -> f32 {
    let [r, g, b] = pigment.map(|c| f32::from(c) / 255.);
    let light = (r + g + b) / 3.;
    let chroma = r.max(g).max(b) - r.min(g).min(b);
    let blend = |lo, hi, t: f32| lo + (hi - lo) * t.clamp(0., 1.);
    let gray = blend(5100., 8800., light / 0.38);
    let pale = blend(2400., 95., (light - 0.65) / 0.23);
    let neutral = blend(gray, pale, (light - 0.46) / 0.18);
    let loose = blend(690., 340., (light - 0.52) / 0.25);
    let amber =
        ((r - g.max(b) - 0.08) / 0.12).clamp(0., 1.) * ((g - b - 0.09) / 0.055).clamp(0., 1.);
    let dense = ((0.50 - light) / 0.14).clamp(0., 1.);
    let earth = blend(loose, 6700., amber * dense);
    let colorful = blend(neutral, earth, (chroma - 0.035) / 0.135);
    // Reserve the reinforcement range for reds with very little green or blue.
    let red = (r - g.max(b) - 0.66) / 0.29;
    blend(colorful, 12500., red)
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

/// Solve both bending moments, including the product of inertia for a
/// diagonal or offset array of supports. Integrate stress over each square
/// face and check its most compressed and most tensile corner.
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
    let area = edge * edge;
    let mut xx = 0.;
    let mut xz = 0.;
    let mut zz = 0.;
    for &(p, _) in feet {
        let [a, b] = offset(p);
        let (dx, dz) = (a - center[0], b - center[1]);
        xx += dx * dx + area / 12.;
        zz += dz * dz + area / 12.;
        xz += dx * dz;
    }
    // A square voxel always contributes finite inertia on both axes,
    // even when every contact center lies exactly on the same line.
    let weight = mass * 9.80665;
    let factor = weight / (area * (xx * zz - xz * xz));
    let gradient = [(zz * x - xz * z) * factor, (xx * z - xz * x) * factor];
    let corner = edge * 0.5 * (gradient[0].abs() + gradient[1].abs());
    let mut worst = 1.;
    let mut failed = None;
    for (i, &(p, m)) in feet.iter().enumerate() {
        let [a, b] = offset(p);
        let pressure =
            weight / (n * area) + gradient[0] * (a - center[0]) + gradient[1] * (b - center[1]);
        let (compression, tension) = joint_strength(m);
        let ratio = ((pressure + corner) / compression).max((-pressure + corner) / tension);
        if ratio > worst {
            worst = ratio;
            failed = Some(i);
        }
    }
    failed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Cell;

    #[test]
    fn an_eccentric_load_can_tip_a_diagonal_row_about_its_weak_axis() {
        let row: Vec<_> = (0..=12)
            .map(|x| (Cell { x, y: 0, z: x }, Material::Stone))
            .collect();
        let edge = crate::voxel_size();
        let balanced = [6. * edge, 6. * edge];
        let offset = [7. * edge, 5. * edge];
        assert_eq!(weakest(5000., balanced, &row), None);
        assert_eq!(weakest(100., offset, &row), None);
        assert!(weakest(5000., offset, &row).is_some());
        let square: Vec<_> = (0..=12)
            .flat_map(|x| (0..=12).map(move |z| (Cell { x, y: 0, z }, Material::Stone)))
            .collect();
        assert_eq!(weakest(5000., offset, &square), None);
    }
}

/// Effective shear stress limit (Pa) of a weathered joint. These are
/// simulation parameters, independent of voxel size and render settings.
pub fn shear_strength(m: Material) -> f64 {
    match m {
        Material::Stone => 3.2e6,
        Material::Wood => 2.8e6,
        Material::Ice => 0.7e6,
        Material::Soil | Material::Grass => 0.10e6,
        Material::Sand => 0.025e6,
        Material::Snow => 0.035e6,
        _ => 0.,
    }
}
