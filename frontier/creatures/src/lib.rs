//! Procedural, clip-free locomotion. SI units, +X forward, +Y up.
//! No camera, wall time, renderer state or species checks in the solver.
use frontier_world::{Cell, Material, VoxelGrid, World};
use glam::{DQuat as Q, DVec3 as V};

mod anatomy;
pub mod articulation;
pub mod balance;
pub mod blueprint;
pub mod checkpoint;
pub mod climb;
pub mod conure;
pub mod dig;
pub mod flock;
pub mod humanoid;
mod locomotion;
pub mod meerkat;
pub mod population;
pub mod route;
mod runtime;
pub mod swim;
pub mod territory;
pub use runtime::{Creature, Flow};
mod wildlife;
pub use anatomy::{individual_seed, Morphology};
pub use locomotion::{Animal, Drive, Foot, PERIOD, TICK};
pub use wildlife::{deer, fox, spider};

/// A solved pose in metres for one presentation frame in the lab.
pub struct Sample {
    pub poses: Vec<Pose>,
    pub loads: Vec<f64>,
    pub speed: f64,
    pub cue: &'static str,
}

/// Geometry stays in the segment's coordinate system, in metres.
/// Colour is packed 0xRRGGBB. Each segment has an independent voxel lattice.
#[derive(Clone, Debug)]
pub struct Block {
    pub center: V,
    pub rgb: u32,
}

#[derive(Clone, Debug)]
pub struct Part {
    pub name: String,
    pub cells: Vec<Block>,
    pub density: f64,
}
impl Part {
    pub fn mass(&self, pitch: f64) -> f64 {
        self.cells.len() as f64 * pitch.powi(3) * self.density
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Pose {
    pub at: V,
    pub orientation: Q,
}
impl Pose {
    pub fn point(self, local: V) -> V {
        self.at + self.orientation * local
    }
}

/// Local -Y follows each leg bone. Pole selects the knee bend plane.
/// Alternating groups can contain any number of limbs.
#[derive(Clone, Debug)]
pub struct Limb {
    pub socket: V,
    pub reach: [f64; 2],
    pub pole: V,
    pub rest: V,
    /// Minimum and maximum knee flexion in radians. Zero is straight.
    pub flexion: [f64; 2],
    pub group: usize,
    pub force_limit: f64,
    pub pieces: [Part; 3],
}
impl Limb {
    fn length_at(&self, angle: f64) -> f64 {
        let [a, b] = self.reach;
        (a * a + b * b + 2. * a * b * angle.cos()).max(0.).sqrt()
    }
    pub fn max_length(&self) -> f64 {
        self.length_at(self.flexion[0])
    }
    pub fn min_length(&self) -> f64 {
        self.length_at(self.flexion[1])
    }
    /// Law of cosines, with deterministic limits at full fold and extension.
    pub fn knee(&self, root: V, end: V, body: Q) -> V {
        let [a, b] = self.reach;
        let d = (end - root)
            .length()
            .clamp(self.min_length(), self.max_length())
            .max(1e-9);
        let axis = (end - root).try_normalize().unwrap_or(-V::Y);
        let pole = (body * self.pole)
            .reject_from_normalized(axis)
            .try_normalize()
            .unwrap_or_else(|| axis.any_orthonormal_vector());
        let u = (a * a - b * b + d * d) / (2. * d);
        root + axis * u + pole * (a * a - u * u).max(0.).sqrt()
    }
}

/// Secondary movement is an explicit property of a chain. A tail on
/// a two-legged rig must not accidentally act as an arm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChainMotion {
    /// Follow the body with inertial lag and passive contact response.
    Follow,
    /// Steer the terminal link toward the drive's gaze direction.
    Gaze,
    /// Counter-swing against the same-side leg of a two-legged rig.
    ArmSwing,
    /// Articulated backbone, extending caudally along local -X. With no
    /// legs this is the actuator and ground support of a crawling body.
    Spine,
}

/// A compliant secondary chain. Each delta points from the previous
/// link's centre (or the socket) to this part's centre in the rest pose.
/// Head-like terminals can steer toward a gaze direction.
#[derive(Clone, Debug)]
pub struct Chain {
    pub socket: V,
    pub links: Vec<(Part, V)>,
    pub stiffness: f64,
    pub motion: ChainMotion,
}

#[derive(Clone, Debug)]
pub struct Rig {
    pub pitch: f64,
    pub trunk: Part,
    pub limbs: Vec<Limb>,
    pub chains: Vec<Chain>,
    pub clearance: f64,
    pub stride: f64,
    pub lift: f64,
    pub swing_seconds: f64,
}
impl Rig {
    /// Closest vertebra along the forward axis in the straight bind pose.
    /// Returns (index among all chain links, rest centre). A tie with
    /// the trunk stays on the trunk. Both solvers use the same mount.
    pub(crate) fn spine_mount(&self, socket: V) -> Option<(usize, V)> {
        let mut index = 0;
        for c in &self.chains {
            if c.motion == ChainMotion::Spine {
                let mut centre = c.socket;
                let mut best = socket.x.abs();
                let mut mount = None;
                for (i, (_, d)) in c.links.iter().enumerate() {
                    centre += *d;
                    let distance = (socket.x - centre.x).abs();
                    if distance < best {
                        mount = Some((index + i, centre));
                        best = distance;
                    }
                }
                return mount;
            }
            index += c.links.len();
        }
        None
    }

    /// Parent of the leg in Rig::parts order. It may follow the leg
    /// in that order when the hip is mounted on the spine.
    pub fn leg_parent(&self, limb: &Limb) -> usize {
        self.spine_mount(limb.socket)
            .map_or(0, |(link, _)| 1 + self.limbs.len() * 3 + link)
    }

    pub fn is_crawler(&self) -> bool {
        self.limbs.is_empty()
            && self.chains.len() == 1
            && self.chains[0].motion == ChainMotion::Spine
    }

    /// Stable order for publishing a body-local voxel instance per part.
    pub fn parts(&self) -> impl Iterator<Item = &Part> {
        std::iter::once(&self.trunk)
            .chain(self.limbs.iter().flat_map(|l| l.pieces.iter()))
            .chain(
                self.chains
                    .iter()
                    .flat_map(|c| c.links.iter().map(|(p, _)| p)),
            )
    }
    pub fn validate(&self) -> Result<(), &'static str> {
        if ![
            self.pitch,
            self.clearance,
            self.stride,
            self.lift,
            self.swing_seconds,
        ]
        .iter()
        .all(|x| x.is_finite() && *x > 0.)
            || self.parts().any(|p| {
                p.density <= 0.
                    || !p.density.is_finite()
                    || p.cells.is_empty()
                    || p.cells.iter().any(|b| !b.center.is_finite())
            })
        {
            return Err("invalid dimensions or empty voxel part");
        }
        for l in &self.limbs {
            if !l.socket.is_finite()
                || !l.rest.is_finite()
                || !l.pole.is_finite()
                || l.pole.length_squared() < 1e-12
                || !l.reach.iter().all(|x| *x > 0. && x.is_finite())
                || !l.force_limit.is_finite()
                || l.force_limit <= 0.
                || !(0.0..=std::f64::consts::PI).contains(&l.flexion[1])
                || !(0.0..=l.flexion[1]).contains(&l.flexion[0])
                || !(l.min_length()..=l.max_length()).contains(&(l.rest - l.socket).length())
            {
                return Err("invalid limb or unreachable rest pose");
            }
        }
        let mut spine = false;
        for c in &self.chains {
            if c.motion == ChainMotion::Spine {
                if spine
                    || c.links.len() > 24
                    || c.links.iter().any(|(_, d)| {
                        d.y != 0. || d.z != 0. || !(0.75..=4.).contains(&(-d.x / self.pitch))
                    })
                    || !(1.0..=100.).contains(&c.stiffness)
                    || (self.limbs.is_empty()
                        && (!self.is_crawler() || c.socket != V::ZERO || c.links.len() < 5))
                {
                    return Err("expected one caudal spine (crawling requires 5 to 24 links from the origin)");
                }
                spine = true;
            }
            if c.motion == ChainMotion::ArmSwing && (self.limbs.len() != 2 || c.socket.z == 0.) {
                return Err("arm swing requires a lateral socket and two legs");
            }
            if c.links.is_empty()
                || !c.socket.is_finite()
                || !c.stiffness.is_finite()
                || c.stiffness < 0.
                || c.links
                    .iter()
                    .any(|(_, v)| !v.is_finite() || v.length_squared() < 1e-12)
            {
                return Err("invalid chain");
            }
        }
        Ok(())
    }
}

/// Query *current* occupancy. A surface can have a floor, a ceiling and
/// another walkable layer at the same XZ. Never treat the highest Y as ground.
pub trait Terrain {
    fn grid(&self) -> VoxelGrid;
    fn material(&self, cell: Cell) -> Material;
    /// Include nonblocking vegetation for the infrequent feeding probes.
    /// Override this if the collision provider caches only solid cells.
    fn forage(&self, cell: Cell) -> Material {
        self.material(cell)
    }
    /// Conservative broad phase for a closed, metre-space box. Return
    /// false only if no blocking voxel touches it, including its boundary.
    /// When in doubt defer to the individual current material queries.
    fn may_block(&self, _lo: V, _hi: V) -> bool {
        true
    }
    fn floor(&self, p: V, up: f64, down: f64) -> Option<f64> {
        let grid = self.grid();
        let mut c = grid.checked_cell((p + V::Y * up).to_array())?;
        let bottom = grid.checked_cell((p - V::Y * down).to_array())?.y;
        let mut open = !self.material(Cell { y: c.y + 1, ..c }).is_blocking();
        while c.y >= bottom {
            let solid = self.material(c).is_blocking();
            if solid && open {
                return Some((c.y + 1) as f64 * grid.size_m());
            }
            open = !solid;
            if c.y == bottom {
                break;
            }
            c.y -= 1;
        }
        None
    }
}
impl Terrain for World {
    fn grid(&self) -> VoxelGrid {
        frontier_world::voxel_grid()
    }
    fn material(&self, c: Cell) -> Material {
        World::material(self, c)
    }
}

#[cfg(test)]
mod tests;
