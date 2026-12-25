//! Shared brush for growing face-connected plants on the native grid.
use frontier_world::{vegetation::PlantVoxel, Cell, Material};
use glam::IVec3;

#[derive(Default)]
pub(super) struct Plant(pub(super) Vec<PlantVoxel>);

impl Plant {
    pub(super) fn stroke(
        &mut self,
        a: IVec3,
        b: IVec3,
        radius: i32,
        material: Material,
        color: [f32; 3],
    ) {
        let delta = b - a;
        let steps = delta.abs().max_element().max(1);
        let mut p = a;
        for j in 0..=steps {
            let end = a + delta * j / steps;
            for axis in 0..3 {
                if end[axis] == p[axis] && (j != 0 || axis != 0) {
                    continue;
                }
                p[axis] = end[axis];
                for z in -radius..=radius {
                    for x in -radius..=radius {
                        let d = x * x + z * z;
                        if d > radius * radius + radius / 2 {
                            continue;
                        }
                        let cell = Cell {
                            x: (p.x + x) as i64,
                            y: p.y as i64,
                            z: (p.z + z) as i64,
                        };
                        let groove = if radius >= 3 && (x + z).rem_euclid(3) == 0 {
                            0.78
                        } else {
                            1.
                        };
                        self.0.push(PlantVoxel {
                            cell,
                            material,
                            color: color.map(|v| v * groove),
                        });
                    }
                }
            }
        }
    }
}
