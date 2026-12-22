use super::*;
use wgpu::util::DeviceExt;

pub(crate) struct Display {
    pipeline: wgpu::RenderPipeline,
    group: wgpu::BindGroup,
    uniform: wgpu::Buffer,
    hull: wgpu::Buffer,
    canvas: wgpu::Buffer,
}
impl Display {
    fn bind(
        device: &wgpu::Device,
        pipeline: &wgpu::RenderPipeline,
        u: &wgpu::Buffer,
        h: &wgpu::Buffer,
        c: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Frigate sparse volumes"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: u.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: h.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: c.as_entire_binding(),
                },
            ],
        })
    }
    fn canvas_buffer(device: &wgpu::Device, bytes: u64) -> wgpu::Buffer {
        let limit = device.limits().max_storage_buffer_binding_size as u64;
        assert!(
            bytes <= limit,
            "frigate canvas volume exceeds adapter limits"
        );
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Running rigging"),
            size: (bytes + bytes / 3).min(limit),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        samples: u32,
        voyage: &Voyage,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Native frigate"),
            source: wgpu::ShaderSource::Wgsl(include_str!("frigate.wgsl").into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Constitution native occupancy"),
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
            label: Some("Frigate view"),
            size: 144,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut m = Model::default();
        m.reset();
        hull::build(&mut m);
        rig::build(&mut m);
        eprintln!(
            "Constitution hull and standing rig: {} cells, {} bytes, {} clipped",
            m.count,
            m.words.len() * 4,
            m.clipped
        );
        let hull = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Frigate fixed volume"),
            contents: bytemuck::cast_slice(&m.words),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let ship = &voyage.ship;
        m.moving(&ship.rig, ship.rudder, ship.anchor, ship.ports);
        eprintln!(
            "Constitution canvas: {} cells, {} bytes, {} clipped",
            m.count,
            m.words.len() * 4,
            m.clipped
        );
        let canvas = Self::canvas_buffer(device, (m.words.len() * 4) as u64);
        queue.write_buffer(&canvas, 0, bytemuck::cast_slice(&m.words));
        let group = Self::bind(device, &pipeline, &uniform, &hull, &canvas);
        Self {
            pipeline,
            group,
            uniform,
            hull,
            canvas,
        }
    }
    pub(crate) fn update(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        voyage: &mut Voyage,
        camera: Camera,
        aspect: f32,
        sun: Vec3,
        locked: bool,
    ) {
        let ship = &voyage.ship;
        let local = ship.rotation.conjugate();
        let f = camera.direction();
        let r = f.cross(camera.view_up()).normalize();
        let half = (camera.fov_y.to_radians() * 0.5).tan();
        let mut view = [[0f32; 4]; 9];
        view[0..4].copy_from_slice(
            &glam::Mat4::perspective_rh(camera.fov_y.to_radians(), aspect, 0.025, camera.far)
                .to_cols_array_2d(),
        );
        for (i, vec) in [
            (camera.position - ship.pos).as_vec3(),
            f,
            r * half * aspect,
            r.cross(f) * half,
            sun,
        ]
        .into_iter()
        .enumerate()
        {
            view[4 + i] = (local * vec).extend(0.).to_array();
        }
        queue.write_buffer(&self.uniform, 0, bytemuck::cast_slice(&view));
        let maker = &mut voyage.maker;
        if voyage.clock >= maker.next && maker.spare.is_some() {
            maker.next = voyage.clock + 0.095;
            maker
                .send
                .send((
                    maker.spare.take().unwrap(),
                    ship.rig,
                    ship.rudder,
                    ship.anchor,
                    ship.ports,
                ))
                .expect("sail worker exited");
        }
        let result = if locked && maker.spare.is_none() {
            maker.done.recv().ok()
        } else {
            maker.done.try_recv().ok()
        };
        if let Some(m) = result {
            let size = (m.words.len() * 4) as u64;
            if size > self.canvas.size() {
                self.canvas = Self::canvas_buffer(device, size);
                self.group = Self::bind(
                    device,
                    &self.pipeline,
                    &self.uniform,
                    &self.hull,
                    &self.canvas,
                );
            }
            queue.write_buffer(&self.canvas, 0, bytemuck::cast_slice(&m.words));
            maker.spare = Some(m);
        }
    }
    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.group, &[]);
        pass.draw(0..3, 0..1);
    }
}
