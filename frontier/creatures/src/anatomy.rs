//! Build symmetric, solid native-cell parts from anatomical landmarks.
//! Distances supplied to these helpers are in cells. Convert to metres once
//! at the boundary between the model and the rig.
use super::{Block, Part, Rig, V};
pub(super) use frontier_world::VOXEL_SIZE as S;
use std::collections::BTreeMap;

pub(super) fn pt(x: f64, y: f64, z: f64) -> V {
    V::new(x, y, z) * S
}

pub(super) fn hash(mut n: u32) -> u32 {
    n ^= n >> 16;
    n = n.wrapping_mul(0x7feb352d);
    n ^= n >> 15;
    n = n.wrapping_mul(0x846ca68b);
    n ^ (n >> 16)
}

/// Derive a reproducible appearance from a persistent identity. The 32-bit
/// result is a generator input, not a unique ID. Keep the original identity
/// for saves and edits, even when two individuals have matching appearances.
pub fn individual_seed(world_seed: u64, identity: u64) -> u32 {
    let fold = |v: u64| hash(v as u32 ^ hash((v >> 32) as u32));
    hash(fold(identity) ^ fold(world_seed).rotate_left(13) ^ 0xb5297a4d)
}

/// Dimensionless traits in [0, 1]. Species decide how much each trait
/// contributes to anatomy. A larger frame tends to carry more muscle, and
/// young animals tend to be shorter and have less developed ornaments.
/// Maturity is a snapshot of development, not a simulated life cycle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Morphology {
    pub maturity: f64,
    pub build: f64,
    pub stature: f64,
    pub muscle: f64,
    pub bulk: f64,
    pub pigment: f64,
    pub pattern: f64,
    pub ornament: f64,
}

impl Morphology {
    pub fn from_seed(seed: u32) -> Self {
        // Independent channels keep later features from re-rolling earlier
        // ones and avoid making appearance depend on construction order.
        let sample = |channel: u32| {
            f64::from(hash(seed ^ channel.wrapping_mul(0x9e3779b9))) / f64::from(u32::MAX)
        };
        let maturity = sample(5);
        let build = sample(6);
        let stature = 0.55 * sample(2) + 0.30 * maturity + 0.15 * build;
        let muscle = 0.45 * sample(1) + 0.35 * build + 0.20 * maturity;
        Self {
            maturity,
            build,
            stature,
            muscle,
            bulk: 0.55 * sample(4) + 0.45 * muscle,
            pigment: 0.85 * sample(13) + 0.15 * build,
            pattern: 0.80 * sample(10) + 0.20 * (1. - maturity),
            ornament: maturity * (0.84 * build + 0.16 * sample(3)),
        }
    }

    /// Scale the species' force budget with muscle development. Keep a
    /// reserve above static support even when a large coat or antlers add
    /// weight. Foot masses and inertia are still taken from actual cells.
    pub(super) fn condition(self, mut rig: Rig) -> Rig {
        let mass: f64 = rig.parts().map(|p| p.mass(rig.pitch)).sum();
        let load = mass * frontier_physics::GRAVITY as f64 / rig.limbs.len() as f64;
        for leg in &mut rig.limbs {
            leg.force_limit = (leg.force_limit * (0.75 + 0.5 * self.muscle)).max(3.15 * load);
        }
        rig
    }
}

/// Interpolate between two coat colours. The same pigmentation controls
/// markings and shade on adjacent parts, including the moving legs.
pub(super) fn mix(dark: u32, bright: u32, t: f64) -> u32 {
    [0, 8, 16]
        .into_iter()
        .map(|shift| {
            let a = f64::from((dark >> shift) & 255);
            let b = f64::from((bright >> shift) & 255);
            ((a + (b - a) * t.clamp(0., 1.)).round() as u32) << shift
        })
        .sum()
}

pub(super) fn tone(color: u32, d: i32) -> u32 {
    [0, 8, 16]
        .into_iter()
        .map(|s| ((((color >> s) & 255) as i32 + d).clamp(0, 255) as u32) << s)
        .sum()
}

/// Integer paint operations may overlap without double-counting mass.
#[derive(Default)]
pub(super) struct Paint(BTreeMap<[i32; 3], u32>);
impl Paint {
    pub fn put(&mut self, x: i32, y: i32, z: i32, c: u32) {
        self.0.insert([x, y, z], c);
    }
    pub fn finish(self, name: &str, seed: u32, density: f64) -> Part {
        Part {
            name: name.to_owned(),
            density,
            cells: self
                .0
                .into_iter()
                .enumerate()
                .map(|(i, ([x, y, z], color))| {
                    let shade = (hash(seed.wrapping_add(i as u32)) % 13) as i32 - 6;
                    Block {
                        center: pt(x as f64, y as f64, z as f64),
                        rgb: tone(color, shade),
                    }
                })
                .collect(),
        }
    }
    /// Sweep solid ellipses down the spine. Each station specifies X,
    /// dorsal height, ventral height and half-width. Independent heights
    /// let the belly tuck up without mirroring the change in the back.
    pub fn loft(
        &mut self,
        stations: &[(i32, f64, f64, f64)],
        mut colour: impl FnMut(i32, i32, i32) -> u32,
    ) {
        for (i, pair) in stations.windows(2).enumerate() {
            let [(x0, t0, b0, w0), (x1, t1, b1, w1)] = [pair[0], pair[1]];
            assert!(x1 > x0 && t0 > b0 && t1 > b1 && w0 > 0. && w1 > 0.);
            for x in x0 + i32::from(i != 0)..=x1 {
                let u = f64::from(x - x0) / f64::from(x1 - x0);
                let t = t0 + (t1 - t0) * u;
                let b = b0 + (b1 - b0) * u;
                let w = w0 + (w1 - w0) * u;
                for y in b.ceil() as i32..=t.floor() as i32 {
                    let v = (2. * y as f64 - t - b) / (t - b);
                    let zmax = (w * (1. - v * v).max(0.).sqrt()).floor() as i32;
                    for z in -zmax..=zmax {
                        self.put(x, y, z, colour(x, y, z.abs()));
                    }
                }
            }
        }
    }
}
