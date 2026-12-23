//! Conservative correction for small sealed pockets in the analytic ocean.
//! A component is dry only after checking its complete native face boundary.
//! Unknown, large, edited, and surface-connected regions retain their original water.

use crate::{highlands, Cell, Material, World};
use std::collections::HashSet;

const RADIUS: i64 = 128; // eight metres
const SAMPLE_BUDGET: usize = 65_536;

fn neighbours(c: Cell, step: i64) -> [Cell; 6] {
    [
        Cell { y: c.y - step, ..c },
        Cell { x: c.x - step, ..c },
        Cell { x: c.x + step, ..c },
        Cell { z: c.z - step, ..c },
        Cell { z: c.z + step, ..c },
        // LIFO traversal follows a clear path to the ocean surface first.
        Cell { y: c.y + step, ..c },
    ]
}

fn sealed_cells(
    center: Cell,
    starts: impl IntoIterator<Item = Cell>,
    mut budget: usize,
    mut sample: impl FnMut(Cell) -> Option<Material>,
) -> Vec<Cell> {
    let mut dry = Vec::new();
    let mut previous_water = HashSet::new();
    let mut seen = HashSet::new();
    let mut stack = Vec::new();
    let mut water = Vec::new();
    for start in starts {
        seen.clear();
        water.clear();
        stack.clear();
        stack.push(start);
        let mut sealed = true;
        while let Some(c) = stack.pop() {
            if !seen.insert(c) {
                continue;
            }
            if budget == 0 {
                return dry;
            }
            if c.x.abs_diff(center.x) > RADIUS as u64
                || c.y.abs_diff(center.y) > RADIUS as u64
                || c.z.abs_diff(center.z) > RADIUS as u64
                || previous_water.contains(&c)
            {
                sealed = false;
                break;
            }
            budget -= 1;
            match sample(c) {
                Some(Material::Stone) => continue,
                Some(Material::Water) if c.y < 0 => {
                    water.push(c);
                    stack.extend(neighbours(c, 1));
                }
                _ => {
                    sealed = false;
                    break;
                }
            }
        }
        // Never interpret an earlier failed search as a wall. A later search
        // entering any of that water also fails, even via a different probe.
        previous_water.extend(water.iter().copied());
        if sealed {
            dry.append(&mut water);
        }
    }
    dry
}

/// Probe the spawn and a few nearby native cells. Returns the number of new
/// explicit dry overrides. A subsequent breach is left to the live fluid solver.
pub fn dry_near_spawn(world: &mut World, spawn: Cell) -> usize {
    let dry = sealed_near(world, spawn);
    let count = dry.len();
    world.set_fluid_occupancy(dry.into_iter().map(|c| (c, false)));
    count
}

/// Survey a snapshot. Discard the result if nearby occupancy changes.
pub fn sealed_near(world: &World, spawn: Cell) -> Vec<Cell> {
    if !world.is_highlands()
        || spawn.y > RADIUS
        || spawn.y < (highlands::HEIGHT_RANGE[0] * 16.) as i64
        || spawn.x.unsigned_abs() > 8_000_000
        || spawn.z.unsigned_abs() > 8_000_000
    {
        return Vec::new();
    }
    let center = Cell {
        y: spawn.y.min(-1),
        ..spawn
    };
    let probes = std::iter::once(center).chain(
        [16, 32, 64]
            .into_iter()
            .flat_map(|step| neighbours(center, step))
            .filter(|c| c.y < 0),
    );
    // Ignore vegetation as a seal. Player edits and fluid history are
    // ambiguous, so reject the entire component if either is encountered.
    let terrain = world.fbm_terrain().unwrap();
    sealed_cells(center, probes, SAMPLE_BUDGET, |c| {
        (!world.has_cell_override(c)).then(|| terrain.highlands_material(c))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: Cell = Cell { x: 0, y: -2, z: 0 };
    const TOP: Cell = Cell { y: -1, ..START };

    fn pocket(c: Cell) -> Option<Material> {
        Some(if c == START || c == TOP {
            Material::Water
        } else {
            Material::Stone
        })
    }

    #[test]
    fn closed_pocket_is_atomic_and_duplicate_probes_do_not_double_count() {
        assert_eq!(sealed_cells(START, [START, TOP], 64, pocket), [START, TOP]);
        assert!(sealed_cells(START, [START], 3, pocket).is_empty());
    }

    #[test]
    fn single_open_or_edited_face_rejects_entire_pocket_from_both_ends() {
        for gap in [Some(Material::Air), None] {
            let result = sealed_cells(START, [TOP, START], 64, |c| {
                if c.y == 0 {
                    gap
                } else {
                    pocket(c)
                }
            });
            assert!(result.is_empty());
        }
    }

    #[test]
    fn reaching_search_boundary_cannot_drain_a_tunnel() {
        let result = sealed_cells(START, [START], 2048, |c| {
            Some(if c.y == START.y && c.z == 0 {
                Material::Water
            } else {
                Material::Stone
            })
        });
        assert!(result.is_empty());
    }
}
