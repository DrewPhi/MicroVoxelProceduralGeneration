use crate::{spillway::WaterRun, water_voxels::MAX_AIRBORNE, Camera};
use bytemuck::{Pod, Zeroable};
use frontier_world::{voxel_size, Cell};
use glam::{DVec3, Vec3};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct View {
    matrix: [[f32; 4]; 4],
    sun_and_edge: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Instance {
    center: [f32; 3],
    shape: u32,
}

pub(crate) struct Display {
    pipeline: wgpu::RenderPipeline,
    view: wgpu::Buffer,
    bind: wgpu::BindGroup,
    instances: wgpu::Buffer,
    visible: Vec<Instance>,
    cubes: u32,
    pub samples: u32,
}

impl Display {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat, samples: u32) -> Self {
        let buffer = |label, size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let view = buffer(
            "airborne water view",
            size_of::<View>() as u64,
            wgpu::BufferUsages::UNIFORM,
        );
        let instances = buffer(
            "native airborne water cells",
            (MAX_AIRBORNE * size_of::<Instance>()) as u64,
            wgpu::BufferUsages::VERTEX,
        );
        let spray = crate::woodland_volume::render_option("FRONTIER_BACKLIT_SPRAY", false);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("native airborne water voxels"),
            source: wgpu::ShaderSource::Wgsl(format!("const BACKLIT_SPRAY={spray};\n{}\n{}",
                include_str!("water.wgsl"), include_str!("water_voxel_gpu.wgsl")).into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("native airborne water voxels"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: size_of::<Instance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Uint32],
                }],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fragment"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendState::ALPHA_BLENDING.color,
                        alpha: wgpu::BlendComponent::REPLACE,
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::LessEqual,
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
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("native airborne water view"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: view.as_entire_binding(),
            }],
        });
        Self {
            pipeline,
            view,
            bind,
            instances,
            visible: Vec::with_capacity(MAX_AIRBORNE),
            cubes: 0,
            samples,
        }
    }

    pub fn update(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        cells: &[Cell],
        optics: &[u8],
        runs: &[WaterRun],
        camera: Camera,
    ) {
        self.visible.clear();
        let radius = voxel_size() as f32 * 0.87;
        let forward = camera.direction();
        let limit = camera.far + radius;
        // A supplied jet, when present, occupies the prefix. The rest
        // of the airborne water retains its normal spray material.
        debug_assert!(optics.len() <= cells.len());
        self.visible.extend(cells.iter().enumerate().filter_map(|(i,cell)| {
            let center = (DVec3::from_array(cell.center_m()) - camera.position).as_vec3();
            (center.length_squared() < limit * limit && center.dot(forward) >= -radius).then_some(
                Instance {
                    center: center.to_array(),
                    shape: 1 | (1 << 16) | (u32::from(optics.get(i).copied().unwrap_or(0)) << 23),
                },
            )
        }));
        self.cubes = self.visible.len() as u32;
        let edge = voxel_size();
        self.visible.extend(runs.iter().filter_map(|run| {
            let offset =
                DVec3::new(f64::from(run.width - 1), f64::from(run.height - 1), 0.) * (0.5 * edge);
            let center =
                (DVec3::from_array(run.cell.center_m()) + offset - camera.position).as_vec3();
            let radius =
                (f32::from(run.width).hypot(f32::from(run.height)) + 1.) * (edge as f32 * 0.5);
            let axis = usize::from((run.face - 1) % 3);
            let half =
                [f32::from(run.width), f32::from(run.height), 1.][axis] * (edge as f32 * 0.5);
            let outward = if run.face <= 3 { 1. } else { -1. };
            if outward * center[axis] + half >= 0. {
                return None;
            }
            (center.length_squared() < (camera.far + radius).powi(2)
                && center.dot(forward) >= -radius)
                .then_some(Instance {
                    center: center.to_array(),
                    shape: u32::from(run.width)
                        | (u32::from(run.height) << 16)
                        | (u32::from(run.optics) << 23)
                        | (u32::from(run.face) << 29),
                })
        }));
        let bytes = (self.visible.len() * size_of::<Instance>()) as u64;
        if bytes > self.instances.size() {
            self.instances = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("water voxel runs"),
                size: bytes.next_power_of_two(),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::VERTEX,
                mapped_at_creation: false,
            });
        }
        if !self.visible.is_empty() {
            queue.write_buffer(&self.instances, 0, bytemuck::cast_slice(&self.visible));
        }
    }

    pub fn prepare(&self, queue: &wgpu::Queue, camera: Camera, aspect: f32, sun: Vec3) {
        if !self.visible.is_empty() {
            queue.write_buffer(
                &self.view,
                0,
                bytemuck::bytes_of(&View {
                    matrix: camera.matrix(camera.position, aspect).to_cols_array_2d(),
                    sun_and_edge: sun.extend(voxel_size() as f32).to_array(),
                }),
            );
        }
    }

    pub fn draw<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>) {
        if !self.visible.is_empty() {
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind, &[]);
            pass.set_vertex_buffer(0, self.instances.slice(..));
            if self.cubes != 0 {
                pass.draw(0..36, 0..self.cubes);
            }
            if self.cubes < self.visible.len() as u32 {
                pass.draw(0..6, self.cubes..self.visible.len() as u32);
            }
        }
    }
}
