use crate::{
    mining::Mining,
    pickaxe_demo::{data_buffer, Grid, Grids},
    Camera,
};
use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use std::time::Instant;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct View {
    clip: [[f32; 4]; 4],
    forward: [f32; 4],
    right: [f32; 4],
    up: [f32; 4],
    light: [f32; 4],
}

pub struct Display {
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    grid: wgpu::Buffer,
    cells: wgpu::Buffer,
    bind: wgpu::BindGroup,
    grids: Grids,
    pub samples: u32,
}

impl Display {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat, samples: u32) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Native held pick and loose voxel grids"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(
                    include_str!("pickaxe_grid.wgsl"),
                    include_str!("game_mining.wgsl")
                )
                .into(),
            ),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Native mining foreground"),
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
                targets: &[Some(format.into())],
            }),
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::Less,
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: samples,
                ..Default::default()
            },
            multiview: None,
            cache: None,
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Mining camera"),
            size: size_of::<View>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let grid = data_buffer(device, 16 * size_of::<Grid>() as u64);
        let cells = data_buffer(device, 512 * size_of::<u32>() as u64);
        let bind = Self::bind(device, &pipeline, [&uniform, &grid, &cells]);
        Self {
            pipeline,
            uniform,
            grid,
            cells,
            bind,
            grids: Grids::default(),
            samples,
        }
    }

    fn bind(
        device: &wgpu::Device,
        pipeline: &wgpu::RenderPipeline,
        buffers: [&wgpu::Buffer; 3],
    ) -> wgpu::BindGroup {
        let entries: [_; 3] = std::array::from_fn(|i| wgpu::BindGroupEntry {
            binding: i as u32,
            resource: buffers[i].as_entire_binding(),
        });
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Mining grids and camera"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        })
    }

    pub fn update(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        mining: &Mining,
        camera: Camera,
        active: bool,
        now: Instant,
    ) {
        self.grids.grid.clear();
        self.grids.cells.clear();
        mining.append_grids(camera, active, now, &mut self.grids);
        let mut resize = false;
        for (buffer, needed) in [
            (&mut self.grid, self.grids.grid.len() * size_of::<Grid>()),
            (&mut self.cells, self.grids.cells.len() * size_of::<u32>()),
        ] {
            if needed as u64 > buffer.size() {
                *buffer = data_buffer(device, needed.next_power_of_two() as u64);
                resize = true;
            }
        }
        if resize {
            self.bind = Self::bind(
                device,
                &self.pipeline,
                [&self.uniform, &self.grid, &self.cells],
            );
        }
        if !self.grids.grid.is_empty() {
            queue.write_buffer(&self.grid, 0, bytemuck::cast_slice(&self.grids.grid));
            queue.write_buffer(&self.cells, 0, bytemuck::cast_slice(&self.grids.cells));
        }
    }

    pub fn prepare(&self, queue: &wgpu::Queue, camera: Camera, aspect: f32, sun: Vec3) {
        if self.grids.grid.is_empty() {
            return;
        }
        let forward = camera.direction();
        let right = forward.cross(camera.view_up()).normalize();
        let up = right.cross(forward);
        let half = (0.5 * camera.fov_y.to_radians()).tan();
        let uniform = View {
            clip: camera.matrix(camera.position, aspect).to_cols_array_2d(),
            forward: forward.extend(0.).to_array(),
            right: (right * (half * aspect)).extend(0.).to_array(),
            up: (up * half).extend(0.).to_array(),
            light: sun.extend(0.).to_array(),
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if !self.grids.grid.is_empty() {
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind, &[]);
            pass.draw(0..6, 0..self.grids.grid.len() as u32);
        }
    }
}
