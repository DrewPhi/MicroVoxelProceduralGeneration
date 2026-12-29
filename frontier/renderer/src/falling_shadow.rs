//! Composite moving native voxel shadows with the cached standing canopy.
//! The static depth copy lets each new pose erase its previous shadow without
//! submitting a standing-tree cull or redraw.
use crate::{
    aircraft_shadow::AircraftShadow,
    rolling_woodland_shadow::{ShadowProjection, DEPTH_M},
};
use std::cell::Cell;

pub(super) struct Shadows {
    pub(super) pipeline: wgpu::RenderPipeline,
    pub(super) uniform: wgpu::Buffer,
    device: wgpu::Device,
    base: std::cell::OnceCell<wgpu::Texture>,
    pub(super) pose_revision: Cell<Option<u64>>,
}

impl Shadows {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Detached voxels in directional shadow space"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(
                    include_str!("pickaxe_grid.wgsl"),
                    include_str!("falling_pose.wgsl"),
                    include_str!("falling_shadow.wgsl")
                )
                .into(),
            ),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Detached native shadow casters"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fragment"),
                compilation_options: Default::default(),
                targets: &[],
            }),
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::Less,
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Detached native shadow projection"),
            size: 176,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            pipeline,
            uniform,
            device: device.clone(),
            base: Default::default(),
            pose_revision: Cell::new(None),
        }
    }

    // Only Rolling has a static canopy to cache. Earth draws moving grids
    // into a cleared map and never allocates this second depth texture.
    fn base(&self, receiver: &AircraftShadow) -> &wgpu::Texture {
        self.base.get_or_init(|| {
            self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("Cached standing canopy depth before detached shadows"),
                size: receiver.texture.size(),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Depth32Float,
                usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        })
    }
    #[cfg(test)]
    pub(super) fn changed_depth_samples(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        receiver: &AircraftShadow,
    ) -> usize {
        let size = self.base(receiver).size();
        let row = (size.width * 4).div_ceil(256) * 256;
        let plane = u64::from(row) * u64::from(size.height);
        let data = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Detached shadow regression readback"),
            size: 2 * plane,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut commands = device.create_command_encoder(&Default::default());
        for (i, source) in [self.base(receiver), &receiver.texture]
            .into_iter()
            .enumerate()
        {
            let mut source = source.as_image_copy();
            source.aspect = wgpu::TextureAspect::DepthOnly;
            commands.copy_texture_to_buffer(
                source,
                wgpu::TexelCopyBufferInfo {
                    buffer: &data,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: i as u64 * plane,
                        bytes_per_row: Some(row),
                        rows_per_image: Some(size.height),
                    },
                },
                size,
            );
        }
        queue.submit(Some(commands.finish()));
        let (tx, rx) = std::sync::mpsc::channel();
        data.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        device.poll(wgpu::Maintain::Wait);
        rx.recv().unwrap().unwrap();
        let mapped = data.slice(..).get_mapped_range();
        let (base, merged) = mapped.split_at(plane as usize);
        base.chunks_exact(row as usize)
            .zip(merged.chunks_exact(row as usize))
            .map(|(a, b)| {
                a[..(4 * size.width) as usize]
                    .chunks_exact(4)
                    .zip(b.chunks_exact(4))
                    .filter(|(a, b)| {
                        let a = f32::from_le_bytes((*a).try_into().unwrap());
                        let b = f32::from_le_bytes((*b).try_into().unwrap());
                        b + 1e-6 < a
                    })
                    .count()
            })
            .sum()
    }

    pub(super) fn compose<'a>(
        &'a self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        projection: ShadowProjection,
        receiver: &AircraftShadow,
        static_redrawn: bool,
        revision: u64,
        eye: [[f32; 4]; 2],
        casters: impl Iterator<Item = (&'a wgpu::BindGroup, u32)> + Clone,
    ) {
        if self.pose_revision.get().is_none() && casters.clone().next().is_none() {
            return;
        }
        if static_redrawn {
            encoder.copy_texture_to_texture(
                receiver.texture.as_image_copy(),
                self.base(receiver).as_image_copy(),
                self.base(receiver).size(),
            );
        } else if self.pose_revision.get() == Some(revision) {
            return;
        } else {
            encoder.copy_texture_to_texture(
                self.base(receiver).as_image_copy(),
                receiver.texture.as_image_copy(),
                self.base(receiver).size(),
            );
        }
        self.pose_revision.set(Some(revision));
        self.draw(
            queue,
            encoder,
            projection,
            receiver,
            eye,
            casters,
            wgpu::LoadOp::Load,
        );
    }

    // Earth shades its static terrain independently, so only the native
    // moving grids contribute to that map. It needs no static depth copy.
    pub(super) fn draw<'a>(
        &'a self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        projection: ShadowProjection,
        receiver: &AircraftShadow,
        eye: [[f32; 4]; 2],
        casters: impl Iterator<Item = (&'a wgpu::BindGroup, u32)> + Clone,
        load: wgpu::LoadOp<f32>,
    ) {
        if casters.clone().next().is_none() {
            return;
        }
        let mut uniform = [0f32; 44];
        uniform[..16].copy_from_slice(&projection.matrix.to_cols_array());
        uniform[16..32].copy_from_slice(&projection.matrix.inverse().to_cols_array());
        uniform[36..40].copy_from_slice(&eye[0]);
        uniform[40..44].copy_from_slice(&eye[1]);
        uniform[32..36].copy_from_slice(&projection.light.extend(DEPTH_M).to_array());
        queue.write_buffer(&self.uniform, 0, bytemuck::cast_slice(&uniform));
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Detached native shadows over standing canopy"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &receiver.depth,
                depth_ops: Some(wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_pipeline(&self.pipeline);
        for (bind, count) in casters {
            pass.set_bind_group(0, bind, &[]);
            pass.draw(0..6, 0..count);
        }
    }
}
