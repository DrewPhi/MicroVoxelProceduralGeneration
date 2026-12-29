//! Local reachability for conventional walkers that also paddle.
//! No heightfield or cached waterline. Check one neighbouring column
//! against the previous standing (or virtual swimming) foot plane.
use crate::{Cell, Material, Rig, Terrain, VoxelGrid};

/// A reachable vertical layer at one horizontal address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Support {
    /// First open cell above the bed when standing, or a submerged foot
    /// plane when swimming. Propagate its Y to the next column query.
    pub cell: Cell,
    /// The connected water column supplies support for this step.
    pub floating: bool,
}

/// Geometry of a short-range shore crossing query. Construct once for
/// the walker and voxel grid. Tests centre-line occupancy only. Check the
/// sides independently for a wide body or when passing through a gap.
#[derive(Clone, Copy)]
pub struct Shoreline {
    pitch: f64,
    climb: i64,
    drop: i64,
    clearance: i64,
    draft: i64,
    height: i64,
}

impl Shoreline {
    pub fn new(rig: &Rig, grid: VoxelGrid) -> Self {
        let b = crate::locomotion::Bounds::trunk(rig);
        Self::with_bounds(rig, grid, b)
    }
    pub(crate) fn with_bounds(rig: &Rig, grid: VoxelGrid, b: crate::locomotion::Bounds) -> Self {
        let top = b.at.y + b.half.y;
        // A tall swimmer's pelvis is normally underwater. Estimate how
        // much of the trunk must be submerged to support the remaining
        // mass. Otherwise even a deep-water start looks like a high step.
        let mut depth = rig.clearance;
        if rig.limbs.len() == 2 {
            let rho = super::Water::default().density;
            let mass_per_voxel = |p: &crate::Part, wet: bool, leg: bool| {
                let soak = if wet {
                    super::paddle::filled(p.density, true, leg)
                } else {
                    0.
                };
                p.cells.len() as f64 * (p.density - rho * soak)
            };
            let legs = rig
                .limbs
                .iter()
                .flat_map(|l| &l.pieces)
                .map(|p| mass_per_voxel(p, true, true))
                .sum::<f64>();
            let chains = rig
                .chains
                .iter()
                .map(|c| {
                    let wet = c.motion == crate::ChainMotion::ArmSwing;
                    c.links
                        .iter()
                        .map(|(p, _)| mass_per_voxel(p, wet, false))
                        .sum::<f64>()
                })
                .sum::<f64>();
            let demand = mass_per_voxel(&rig.trunk, false, false) + legs + chains;
            let fraction = (demand / (rig.trunk.cells.len() as f64 * rho)).clamp(0., 1.);
            depth += (b.at.y + b.half.y * (2. * fraction - 1.)).max(0.);
        }
        let pitch = grid.size_m();
        let steps = (0.98 * rig.lift / pitch).floor() as i64;
        Self {
            pitch,
            climb: steps.max(1),
            drop: (1.3 * rig.lift / pitch).floor().max(1.) as i64,
            clearance: (depth / pitch).round().max(1.) as i64,
            draft: (0.5 * depth / pitch).ceil().max(2.) as i64,
            height: ((rig.clearance + top) / pitch).ceil().max(1.) as i64,
        }
    }
    /// Input X,Z are the neighbouring horizontal address and Y is the
    /// previous foot plane. Returns None on a blocked or unsupported step.
    /// A positive answer is a planning estimate. Actual pressure, traction
    /// and individual paw contacts determine whether a rig can cross.
    pub fn advance(&self, terrain: &impl Terrain, c: Cell) -> Option<Support> {
        if terrain.grid().size_m() != self.pitch {
            return None;
        }
        let low = c.y.checked_sub(self.drop)?;
        let high = c.y.checked_add(self.climb)?;
        let at = |y| terrain.material(Cell { y, ..c });
        let mut next = c.y;
        // A player-built step may be a single slab over a void. Look
        // within one step for its top, even when ankle height is clear.
        // Anything higher is an obstacle or a separate overhead layer.
        if let Some(top) = (c.y..high).rev().find(|&y| at(y).is_blocking()) {
            next = top + 1;
        }
        let mut floating = false;
        if next == c.y {
            let bottom = low.checked_sub(1)?;
            for y in (bottom..c.y).rev() {
                let material = at(y);
                if material.is_blocking() {
                    next = y + 1;
                    break;
                }
                if material == Material::Water {
                    // A connected layer needs a free surface and enough
                    // draft. A sheet of spray cannot support a step.
                    let max_head = high.checked_add(self.clearance)?;
                    let mut head = y + 1;
                    while at(head) == Material::Water {
                        if head >= max_head {
                            return None;
                        }
                        head += 1;
                    }
                    if at(head) == Material::Air
                        && (head.checked_sub(self.draft)?..head).all(|k| at(k) == Material::Water)
                    {
                        let neutral = head.checked_sub(self.clearance)?.max(low);
                        // Keep using the bed until flotation is shallower.
                        // A descent can enter deep water by stages.
                        if let Some(floor) = (neutral.checked_sub(1)?..y)
                            .rev()
                            .find(|&k| at(k).is_blocking())
                        {
                            next = floor + 1;
                        } else {
                            next = neutral;
                            floating = true;
                        }
                        break;
                    }
                }
                if y == bottom {
                    return None;
                }
            }
        }
        let roof = next.checked_add(self.height)?;
        (next..roof)
            .all(|y| !at(y).is_blocking())
            .then_some(Support {
                cell: Cell { y: next, ..c },
                floating,
            })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use frontier_world::World;

    #[test]
    fn terraces_support_a_crossing_in_either_direction() {
        struct Bay;
        impl Terrain for Bay {
            fn grid(&self) -> VoxelGrid {
                VoxelGrid::DEFAULT
            }
            fn material(&self, c: Cell) -> Material {
                let floor = -((19 - c.x.abs()).max(0) / 2);
                if c.y < floor {
                    Material::Sand
                } else if c.y < 0 {
                    Material::Water
                } else {
                    Material::Air
                }
            }
        }
        let probe = Shoreline::new(&crate::fox(68), Bay.grid());
        for direction in [1, -1] {
            let mut at = Cell {
                x: -24 * direction,
                y: 0,
                z: -9,
            };
            let mut free = 0;
            for x in -23..=24 {
                let s = probe
                    .advance(
                        &Bay,
                        Cell {
                            x: x * direction,
                            ..at
                        },
                    )
                    .unwrap();
                assert!((s.cell.y - at.y).abs() <= probe.drop.max(probe.climb));
                free += usize::from(s.floating);
                at = s.cell;
            }
            assert_eq!(at.y, 0);
            assert!(free > 3);
        }
    }

    #[test]
    fn a_hollow_terrace_is_reachable_but_a_bridge_is_not_the_current_floor() {
        let mut world = World::empty(68);
        let probe = Shoreline::new(&crate::fox(68), world.grid());
        let base = Cell {
            x: -5,
            y: -3,
            z: 27,
        };
        let slab = Cell {
            y: base.y + 1,
            ..base
        };
        world.set(slab, Material::Sand);
        assert_eq!(probe.advance(&world, base).unwrap().cell.y, slab.y + 1);
        world.set(slab, Material::Air);
        world.set(
            Cell {
                y: base.y - 1,
                ..base
            },
            Material::Sand,
        );
        world.set(
            Cell {
                y: base.y + probe.height + 1,
                ..base
            },
            Material::Stone,
        );
        assert_eq!(probe.advance(&world, base).unwrap().cell, base);
    }

    #[test]
    fn film_cliff_and_low_roof_do_not_become_swim_routes() {
        let mut world = World::empty(13);
        let probe = Shoreline::new(&crate::fox(68), world.grid());
        let at = Cell { x: -1, y: 0, z: 9 };
        assert!(probe.advance(&world, at).is_none());
        world.set(Cell { y: -1, ..at }, Material::Water);
        assert!(probe.advance(&world, at).is_none());
        world.set_batch((-16..0).map(|y| (Cell { y, ..at }, Material::Water)));
        let supported = probe.advance(&world, at).unwrap();
        assert!(supported.floating);
        world.set(at, Material::Stone);
        assert!(probe.advance(&world, supported.cell).is_none());
        world.set(at, Material::Air);
        assert!(probe.advance(&world, supported.cell).unwrap().floating);
        world.set_batch((-16..4).map(|y| (Cell { y, ..at }, Material::Stone)));
        assert!(probe.advance(&world, supported.cell).is_none());
    }
}
