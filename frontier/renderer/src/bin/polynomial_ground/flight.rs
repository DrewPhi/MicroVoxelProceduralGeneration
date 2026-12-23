//! Matched camera motion for the column and volume benchmarks.
use glam::{DQuat, DVec3};

/// Travel horizontally along the initial heading while yawing and banking.
/// Turn is in degrees over the entire run, including warmup frames.
pub fn pose(
    eye: DVec3,
    aim: DVec3,
    speed: f64,
    turn: f64,
    fps: u32,
    frames: u32,
    index: u32,
) -> (DVec3, DVec3, DVec3, DVec3) {
    let forward = (aim - eye).normalize();
    let progress = f64::from(index) / f64::from((frames - 1).max(1));
    let yaw = progress * turn.to_radians();
    let dir = DQuat::from_rotation_y(yaw) * forward;
    let straight = forward.with_y(0.).normalize();
    let distance = speed * f64::from(index) / f64::from(fps);
    let bank = (turn * 0.50).to_radians() * (progress * std::f64::consts::PI).sin();
    let right = DQuat::from_axis_angle(dir, bank) * dir.cross(DVec3::Y).normalize();
    (eye + straight * distance, dir, right, right.cross(dir))
}
