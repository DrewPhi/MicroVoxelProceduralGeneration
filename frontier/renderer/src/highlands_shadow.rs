//! World-aligned depth for moving native grids. Unlike static tree lighting
//! these poses can change on every tick, including when the camera is still.
use super::Highlands;
use crate::{
    aircraft_shadow::AircraftShadow,
    rolling_woodland_shadow::{ShadowProjection, DEPTH_M},
    Camera, Gpu,
};
use glam::{DVec3, Mat4, Vec3};

const RESOLUTION: u32 = 1024;
const HALF: f32 = 16.;

pub(super) fn source() -> String {
    concat!(
        include_str!("rolling_woodland_shadow.wgsl"),
        "\n",
        include_str!("highlands.wgsl")
    )
    .replace("ROLLING_WATER_GROUP", "1")
}
pub(crate) struct Moving {
    pub(crate) receiver: AircraftShadow,
    pub(super) bind: wgpu::BindGroup,
}
impl Highlands {
    pub(crate) fn enable_moving_shadows(&mut self, device: &wgpu::Device) -> bool {
        if self.moving.receiver.texture.width() > 1 {
            return false;
        }
        self.moving = Moving::new(device, &self.display, RESOLUTION);
        true
    }
}
impl Moving {
    pub(super) fn new(d: &wgpu::Device, pipeline: &wgpu::RenderPipeline, size: u32) -> Self {
        let receiver = AircraftShadow::with_size(d, size);
        let bind = d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Earth moving shadows"),
            layout: &pipeline.get_bind_group_layout(1),
            entries: &receiver.bindings_at(25),
        });
        Self { receiver, bind }
    }
    pub(super) fn encode(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, cam: Camera) {
        if self.receiver.texture.width() == 1 {
            return;
        }
        if let (Some(display), Some(settings)) = (&gpu.mining_display, &gpu.visual_settings) {
            let sun = settings.terrain_light_direction();
            if sun.y > 0. && !gpu.camera_submerged.get() {
                let p = projection(cam.position, sun);
                if display.earth_shadows(&gpu.queue, encoder, p, &self.receiver) {
                    let strength = (sun.y * 10.).clamp(0., 1.);
                    self.receiver.set_receiver_with_strength(
                        &gpu.queue,
                        Some(p.matrix),
                        0.009 / DEPTH_M,
                        strength,
                    );
                    return;
                }
            }
        }
        self.receiver.set_receiver(&gpu.queue, None, 0.);
    }
}

fn projection(eye: DVec3, light: Vec3) -> ShadowProjection {
    // Keep the texels fixed in light space as the observer moves. Perform
    // the subtraction in double precision even far from the world origin.
    let up = if light.y > 0.97 { Vec3::Z } else { Vec3::Y };
    let right = up.cross(light).normalize();
    let vertical = light.cross(right);
    let pitch = 2. * f64::from(HALF) / f64::from(RESOLUTION);
    let snap = |axis: Vec3| {
        let v = axis.as_dvec3().normalize();
        v * ((eye.dot(v) / pitch).round() * pitch)
    };
    let center = snap(right) + snap(vertical) + snap(light);
    let matrix = Mat4::orthographic_rh(-HALF, HALF, -HALF, HALF, 0., DEPTH_M)
        * Mat4::look_to_rh(light * (DEPTH_M * 0.5), -light, up)
        * Mat4::from_translation((eye - center).as_vec3());
    ShadowProjection {
        light,
        center,
        matrix,
    }
}
#[test]
fn highlands_camera_keeps_moving_shadow_texels_world_aligned() {
    for sun in [Vec3::Y, Vec3::new(-0.75, 0.24, 0.28).normalize()] {
        let a = DVec3::new(-100_002., 35.23, 53_876.3);
        let b = a + DVec3::new(0.44, -0.361, 0.891);
        let p = a + DVec3::new(1., -1.3, 4.);
        let uv = |eye: DVec3| {
            projection(eye, sun)
                .matrix
                .transform_point3((p - eye).as_vec3())
        };
        let d = (uv(a) - uv(b)).truncate() * (RESOLUTION as f32 * 0.5);
        assert!((d - d.round()).abs().max_element() < 0.001);
        assert!(uv(a).z > 0. && uv(a).z < 1.);
    }
}
