//! Use the same pair of world-space condensate volumes as instruments,
//! physics and the atmosphere compositor. The texture stores two RG8
//! snapshots. Each keeps its own world origin through a window shift.
use crate::world_weather::Frame;
use frontier_runtime::weather::{self, Snapshot};
use glam::{DVec3, IVec3};
use std::{cell::RefCell, sync::Arc};

type Packed = [Arc<[[u8; 2]]>; 2];
pub(super) struct Volume {
    texture: wgpu::Texture,
    pub(super) view: wgpu::TextureView,
    pub(super) sampler: wgpu::Sampler,
    uploaded: RefCell<Option<Packed>>,
}

// Coordinates relative to the native eye's integer cell. Do the
// subtraction in double precision before converting to texture space.
fn offset(cell: IVec3, origin: DVec3) -> [f32; 3] {
    let datum = DVec3::Y * f64::from(frontier_world::highlands::DATUM);
    let eye = (cell.as_dvec3() + datum) * frontier_world::VOXEL_SIZE;
    ((eye - origin) / weather::EXTENT.as_dvec3()).as_vec3().to_array()
}

// A deck stays at its location in the atmosphere as the eye climbs.
// Only local rain is sampled at the aircraft. Static skies without a
// simulated volume use the artist's coverage and overcast controls.
pub(super) fn column(snapshot: &Snapshot, eye: DVec3) -> glam::Vec2 {
    let rain = snapshot.sample(eye).rain_rate_mm_h();
    let mut deck = 0f32;
    for i in 0..weather::SIZE[1] {
        let y = snapshot.origin.y + (i as f64 + 0.5) * f64::from(weather::CELL.y);
        let air = snapshot.sample(eye.with_y(y));
        deck = deck.max(if air.resolved { air.cloud } else { air.cloud_potential(y as f32) });
    }
    glam::Vec2::new(rain, deck)
}

impl Volume {
    pub(super) const BYTES: usize = 4 * weather::SIZE[0] * weather::SIZE[1] * weather::SIZE[2];

    pub(super) fn new(d: &wgpu::Device) -> Self {
        let [x, y, z] = weather::SIZE.map(|n| n as u32);
        let texture = d.create_texture(&wgpu::TextureDescriptor {
            label: Some("Earth cloud and rain snapshots"),
            size: wgpu::Extent3d { width: x, height: y, depth_or_array_layers: z },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let sampler = d.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            view: texture.create_view(&Default::default()),
            texture,
            sampler,
            uploaded: RefCell::new(None),
        }
    }

    pub(super) fn prepare(
        &self, queue: &wgpu::Queue, frame: &Frame, fraction: f32, cell: IVec3,
    ) -> [[f32; 4]; 3] {
        let pair = &frame.packed_volume;
        let mut old = self.uploaded.borrow_mut();
        if !old.as_ref().is_some_and(|v| v.iter().zip(pair).all(|(a,b)| Arc::ptr_eq(a, b))) {
            crate::atmosphere::write_weather_snapshots(queue, &self.texture, &pair[0], &pair[1]);
            *old = Some(pair.clone());
        }
        let [ax, ay, az] = offset(cell, frame.previous.origin);
        let [bx, by, bz] = offset(cell, frame.current.origin);
        // Both snapshots include a filter halo around all wet cells.
        // The first visible cloud and rain codes (5 and 2) need at
        // least 5/(255*320) and 2/(255*500) kg/kg respectively, above
        // the thresholds for inclusion in the solver's wet bounds.
        let mut base = weather::EXTENT.y;
        let mut top = 0f32;
        for snapshot in [&frame.previous, &frame.current] {
            if let Some((lo, hi)) = snapshot.wet_bounds {
                base = base.min(lo[1] * weather::EXTENT.y);
                top = top.max(hi[1] * weather::EXTENT.y);
            }
        }
        [
            [ax, ay, az, fraction.clamp(0., 1.)],
            [bx, by, bz, 1.],
            [
                base, top,
                frontier_world::VOXEL_SIZE as f32 / weather::EXTENT.x,
                frontier_world::VOXEL_SIZE as f32 / weather::EXTENT.y,
            ],
        ]
    }
}

#[test]
fn highlands_camera_solver_locations_are_stable_across_climb_and_shift() {
    use frontier_runtime::weather::{Climate, Regime, Simulation};
    use glam::Vec3;
    for x in [-824.125, 56_792_113.1875] {
        let origin = DVec3::new(x, 0., -643.25);
        let ground = (origin * 16.).floor().as_ivec3()
            + IVec3::new(6512, -frontier_world::highlands::DATUM, 751);
        let higher = ground + IVec3::new(91, 99999, -512);
        let expected = Vec3::from_array(offset(ground, origin));
        let seen = Vec3::from_array(offset(higher, origin))
            + (ground - higher).as_vec3() * frontier_world::VOXEL_SIZE as f32 / weather::EXTENT;
        assert!((seen - expected).abs().max_element() < 0.000001);
        let shifted = Vec3::from_array(offset(ground, origin + weather::CELL.as_dvec3()));
        assert!(((expected - shifted) * weather::EXTENT - weather::CELL).abs().max_element() < 0.001);
    }
    let climate = Climate { seed: 88, regime: Regime::Rain, prevailing_wind: Vec3::ZERO };
    let mut sim = Simulation::new(climate, DVec3::ZERO, 42000., |_, _| 150.);
    sim.advance();
    let snapshot = sim.snapshot();
    let low = column(&snapshot, DVec3::Y * 200.);
    let high = column(&snapshot, DVec3::Y * 8000.);
    assert!(low.y > 0.);
    assert_eq!(low.y, high.y);
}
