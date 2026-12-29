//! Shared physical camera, viewport rays and native cell picking.
use crate::native_eye::NativeEye;
use frontier_world::{highlands, World};
use glam::{DVec3, IVec3, Mat4, Vec2, Vec3};

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Camera {
    pub(crate) position: DVec3,
    pub(crate) yaw: f32,
    pub(crate) pitch: f32,
    pub(crate) roll: f32,
    pub(crate) far: f32,
    pub(crate) fov_y: f32,
}
impl Camera {
    pub(crate) fn fixture() -> Self {
        let position = DVec3::new(11., 9., -15.);
        let direction = (DVec3::new(-1., 3., 1.) - position).normalize();
        Self {
            position,
            far: 20000.,
            fov_y: 60.,
            yaw: direction.x.atan2(direction.z) as f32,
            pitch: direction.y.asin() as f32,
            roll: 0.,
        }
    }
    /// Headless comparisons must apply the requested eye before planning coverage.
    pub(crate) fn set_explicit_pose(&mut self, eye: Option<[f64; 3]>, target: Option<[f64; 3]>) {
        if let (Some(eye), Some(target)) = (eye, target) {
            self.position = DVec3::from_array(eye);
            let direction = (DVec3::from_array(target) - self.position).normalize();
            self.yaw = direction.x.atan2(direction.z) as f32;
            self.pitch = direction.y.asin() as f32;
        }
    }
    pub(crate) fn direction(&self) -> Vec3 {
        Vec3::new(
            self.yaw.sin() * self.pitch.cos(),
            self.pitch.sin(),
            self.yaw.cos() * self.pitch.cos(),
        )
    }
    pub(crate) fn matrix(&self, origin: DVec3, aspect: f32) -> Mat4 {
        let eye = (self.position - origin).as_vec3();
        Mat4::perspective_rh(self.fov_y.to_radians(), aspect, 0.025, self.far)
            * Mat4::look_to_rh(eye, self.direction(), self.view_up())
    }
    pub(crate) fn pointer_ray(&self, pointer: Vec2, aspect: f32) -> Vec3 {
        let forward = self.direction();
        let right = forward.cross(self.view_up()).normalize();
        let up = right.cross(forward);
        let ndc = pointer * Vec2::new(2., -2.) + Vec2::new(-1., 1.);
        let half_height = (self.fov_y.to_radians() * 0.5).tan();
        (forward + half_height * (right * ndc.x * aspect + up * ndc.y)).normalize()
    }

    pub(crate) fn view_up(&self) -> Vec3 {
        // Derive the zero-roll frame from heading even with the nose vertical.
        let (sin_yaw, cos_yaw) = self.yaw.sin_cos();
        let (sin_pitch, cos_pitch) = self.pitch.sin_cos();
        let level_up = Vec3::new(-sin_yaw * sin_pitch, cos_pitch, -cos_yaw * sin_pitch);
        glam::Quat::from_axis_angle(self.direction().normalize(), self.roll) * level_up
    }
}

/// The rendered center line uses the uploaded Q19 eye and a Q22 direction.
/// In particular, sin(PI) in f32 is slightly negative. Treating that residue
/// as motion would select the opposite column on a grid plane. Occupancy
/// and reach still come from the live world, independent of render history.
pub(super) fn pick_ray(world: &World, camera: Camera) -> (glam::DVec3, glam::Vec3) {
    let direction = camera.direction();
    if !(world.is_highlands() || world.is_empty_source())
        || frontier_world::voxel_size() != frontier_world::VOXEL_SIZE
        || !camera.position.is_finite()
        || (camera.position * 16.).abs().max_element() > f64::from(i32::MAX - highlands::DATUM)
    {
        return (camera.position, direction);
    }
    let native = NativeEye::from_meters(camera.position);
    let cell = IVec3::from_slice(&native.cell) + IVec3::Y * highlands::DATUM;
    let phase = IVec3::from_slice(&native.phase).as_dvec3() / f64::from(NativeEye::SCALE);
    let origin = (cell.as_dvec3() + phase) * frontier_world::VOXEL_SIZE;
    const Q: f32 = (1 << 22) as f32;
    let d = direction
        .normalize()
        .to_array()
        .map(|v| (v * Q).round_ties_even() / Q);
    (origin, glam::Vec3::from_array(d))
}
