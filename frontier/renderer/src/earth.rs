//! Static boundary for the live Earth, blank construction and survey passes.
//! Application code uses the traits below. Only the selection here knows the
//! concrete cache, shader layout or temporal reconstruction implementation.
use crate::{aircraft_shadow::AircraftShadow, gpu_probe::VegetationTiming, Camera, Result};
use frontier_world::World;
use serde_json::Value;
use std::path::Path;

#[path = "highlands.rs"]
mod highlands;
type Active = highlands::Highlands;

/// Keep the selection private. Opaque borrows make a direct call to any
/// backend-specific method outside this module a compile error.
#[derive(Default)]
pub(crate) struct Installed(Option<Active>);

impl Installed {
    pub fn new(context: &Context<'_>, world: &World, initial: Camera) -> Self {
        Self(Some(Active::new(context, world, initial)))
    }

    pub fn active(&self) -> bool {
        self.0.is_some()
    }

    pub fn get(&self) -> Option<&(impl Backend + Survey)> {
        self.0.as_ref()
    }

    pub fn get_mut(&mut self) -> Option<&mut (impl Backend + Survey)> {
        self.0.as_mut()
    }
}

/// Ephemeral read-only inputs. Never retain a frame, a game session or a
/// swapchain in a terrain cache. Command buffers are owned by the caller.
pub(crate) struct Context<'a> {
    pub device: &'a wgpu::Device,
    pub queue: &'a wgpu::Queue,
    pub scene_format: wgpu::TextureFormat,
    pub sample_count: u32,
    pub visual_settings: Option<&'a crate::settings::VisualSettings>,
    pub weather_frame: Option<&'a crate::world_weather::Frame>,
    pub weather_fraction: f32,
    pub water_time: f32,
    pub camera_submerged: bool,
    pub mining_display: Option<&'a crate::mining_gpu::Display>,
}

/// Each backend owns its derived state. Published revisions are immutable
/// here. Frame encoding and drawing share the host depth and timing passes.
pub(crate) trait Backend: Sized {
    fn range_limit() -> f32;
    fn new(context: &Context<'_>, world: &World, initial: Camera) -> Self;
    fn name(&self) -> &'static str;
    /// Names for the seven optional GPU timestamp slots, in encoding order.
    fn timed_stages(&self) -> Option<[&'static str; 7]>;
    fn update(&mut self, world: &World);
    fn ocean(&self, queue: &wgpu::Queue, surface: crate::water_view::Surface<'_>);
    /// Return true if the receiver changed and the model bindings must be rebuilt.
    fn enable_moving_shadows(&mut self, device: &wgpu::Device) -> bool;
    fn shadow_receiver(&self) -> &AircraftShadow;
    fn encode(
        &self,
        context: &Context<'_>,
        encoder: &mut wgpu::CommandEncoder,
        camera: Camera,
        size: [u32; 2],
        timestamps: Option<wgpu::ComputePassTimestampWrites<'_>>,
        stages: Option<&VegetationTiming<'_>>,
    ) -> Result<()>;
    fn draw(&self, pass: &mut wgpu::RenderPass<'_>);
}

/// Survey operations stay outside the interactive frame loop. A new renderer
/// must make unsupported diagnostics explicit instead of silently using a
/// different backend for captures.
pub(crate) trait Survey {
    fn survey_seed(&mut self, world: &World);
    fn settle_survey_light(&mut self, world: &World) -> Result<()>;
    fn survey_light(&self) -> Result<Value>;
    fn capture_state(&self) -> Value;
    fn annotate_report(&self, report: &mut String) -> Result<()>;
    fn inspect_hits(&self, gpu: &Context<'_>, path: &Path, world: Option<&World>) -> Result<Value>;
}

pub(crate) fn range_limit() -> f32 {
    Active::range_limit()
}

#[test]
fn highlands_camera_installation_adds_no_backend_storage() {
    assert_eq!(size_of::<Installed>(), size_of::<Option<Active>>());
    let mut empty = Installed::default();
    assert!(!empty.active());
    assert!(empty.get().is_none());
    assert!(empty.get_mut().is_none());
}
