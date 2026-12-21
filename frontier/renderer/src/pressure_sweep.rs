//! Time-integrate the linear surface-pressure weight along a fast face.
//! Use the same cell ownership and tie rules as native solid sweeps.
use super::*;
use frontier_world::{raycast_cells, Material};

pub(super) fn swept_depth(
    world: &World,
    surface: Option<&Surface>,
    start: DVec3,
    delta: DVec3,
) -> f32 {
    let length = delta.length();
    if length == 0. {
        return DepthCache::new().depth(world, surface, start);
    }
    let edge = voxel_size();
    let mut weight = 0.;
    raycast_cells(start.to_array(), delta.to_array(), length, |cell| {
        let n = water_cells(world, surface, cell);
        if n == 0 {
            return world
                .blocking_material(cell)
                .is_blocking()
                .then_some(Material::Stone);
        }
        let lower = DVec3::new(cell.x as f64, cell.y as f64, cell.z as f64) * edge;
        let head = (cell.y + i64::from(n)) as f64 * edge;
        let mut min = lower;
        min.y = min.y.max(head - 0.125);
        let upper = lower + DVec3::splat(edge);
        let (mut enter, mut exit) = (0f64, 1f64);
        for a in 0..3 {
            if delta[a] == 0. {
                if start[a] < min[a] || start[a] >= upper[a] {
                    return None;
                }
                continue;
            }
            let l = (min[a] - start[a]) / delta[a];
            let h = (upper[a] - start[a]) / delta[a];
            enter = enter.max(l.min(h));
            exit = exit.min(l.max(h));
        }
        if exit > enter {
            let depth = head - start.y - delta.y * (enter + exit) * 0.5;
            weight += (exit - enter) * (1. - 8. * depth).clamp(0., 1.);
        }
        None
    });
    ((1. - weight.clamp(0., 1.)) * 0.125) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_cell_sheet_integrates_only_the_wet_interval() {
        let c = Cell {
            x: -290,
            y: 950,
            z: 2,
        };
        let mut world = World::new(7);
        world.set_fluid_occupancy([(c, true)]);
        let p = DVec3::from_array(c.center_m());
        let edge = voxel_size();
        for axis in [DVec3::X, DVec3::NEG_Y, DVec3::Z] {
            let delta = axis * (4. * edge);
            let d = swept_depth(&world, None, p - delta * 0.5, delta);
            let expected = 0.25 * (1. - 4. * edge);
            assert!((1. - 8. * d as f64 - expected).abs() < 1e-6);
        }
        world.set(Cell { y: c.y + 1, ..c }, Material::Stone);
        assert_eq!(
            swept_depth(
                &world,
                None,
                p + DVec3::Y * edge * 2.,
                -DVec3::Y * edge * 4.
            ),
            0.125
        );
    }
}
