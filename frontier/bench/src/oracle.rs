//! Independent CPU DDA oracle wrapper and exact visible-voxel counter.
//!
//! Uses `frontier_reference::Snapshot` so benchmark grading never depends on
//! candidate meshes, BVHs, ray tracers, or LOD caches.

use crate::target::CameraPose;
use frontier_reference::{shade, Camera as RefCamera, Snapshot, SKY};
use frontier_world::World;
use std::collections::HashSet;

/// Exact pixel-center oracle render for one `(world_revision, camera_pose)`.
#[derive(Clone, Debug)]
pub struct OracleFrame {
    pub width: u32,
    pub height: u32,
    /// `true` if the pixel-center ray hit a solid voxel face within `[near, far]`.
    pub hit: Vec<bool>,
    /// Center-ray hit distance in meters (`f64::INFINITY` on miss).
    pub distance_m: Vec<f64>,
    /// Row-major linear RGB (`width * height * 3` floats).
    pub linear_rgb: Vec<f32>,
    /// Count of distinct canonical voxel cells hit across the viewport.
    pub visible_surface_voxels: u64,
}

/// Render an exact pixel-center oracle frame from a pre-built `Snapshot`.
pub fn render_oracle_from_snapshot(
    snapshot: &Snapshot,
    pose: &CameraPose,
    width: u32,
    height: u32,
) -> OracleFrame {
    let ref_cam = RefCamera {
        eye: pose.eye,
        target: pose.target,
        fov_y_degrees: pose.fov_y_deg,
        near: pose.near_m,
        far: pose.far_m,
    };
    let n = (width as usize) * (height as usize);
    let mut hit = Vec::with_capacity(n);
    let mut distance_m = Vec::with_capacity(n);
    let mut linear_rgb = Vec::with_capacity(n * 3);
    let mut seen_cells: HashSet<[i64; 3]> = HashSet::new();

    for py in 0..height {
        for px in 0..width {
            let (dir, near_t, far_t) =
                ref_cam.ray(px as f64 + 0.5, py as f64 + 0.5, width as usize, height as usize);
            match snapshot.ray(pose.eye, dir, near_t, far_t, true) {
                Some(h) => {
                    hit.push(true);
                    distance_m.push(h.distance);
                    let c = shade(h);
                    linear_rgb.push(c[0] as f32);
                    linear_rgb.push(c[1] as f32);
                    linear_rgb.push(c[2] as f32);
                    seen_cells.insert(h.cell);
                }
                None => {
                    hit.push(false);
                    distance_m.push(f64::INFINITY);
                    linear_rgb.push(SKY[0] as f32);
                    linear_rgb.push(SKY[1] as f32);
                    linear_rgb.push(SKY[2] as f32);
                }
            }
        }
    }

    OracleFrame {
        width,
        height,
        hit,
        distance_m,
        linear_rgb,
        visible_surface_voxels: seen_cells.len() as u64,
    }
}

/// Convenience helper: snapshot a canonical `World` crop and raycast it.
pub fn render_oracle(
    world: &World,
    min_cell: [i64; 3],
    size_cells: [usize; 3],
    pose: &CameraPose,
    width: u32,
    height: u32,
) -> OracleFrame {
    let snapshot = Snapshot::from_world(world, min_cell, size_cells);
    render_oracle_from_snapshot(&snapshot, pose, width, height)
}
