//! Vulkan experiment on the same immutable runs as the f64 visibility path.
//! Unresolved fragments are explicitly flagged. The study compares raw GPU
//! results with the CPU image before any fallback.
use super::*;
use crate::Result;
use wgpu::util::DeviceExt;

pub(super) struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    params: wgpu::Buffer,
    output: wgpu::Buffer,
    read: wgpu::Buffer,
    pipeline: wgpu::ComputePipeline,
    replay: wgpu::ComputePipeline,
    lit: wgpu::Buffer,
    bind: wgpu::BindGroup,
    side: i32,
    height: i32,
    pub name: String,
    pub bytes: usize,
}

impl Gpu {
    pub fn new(scene: &Scene) -> Result<Self> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..Default::default()
        });
        let adapter = pollster::block_on(instance.request_adapter(&Default::default()))
            .ok_or("No Vulkan adapter")?;
        let info = adapter.get_info();
        if info.device_type == wgpu::DeviceType::Cpu {
            return Err("Hardware GPU required".into());
        }
        let (device, queue) =
            pollster::block_on(adapter.request_device(&Default::default(), None))?;
        let shader = std::fs::read_to_string("renderer/src/unified/visibility.wgsl")?;
        let shader = shader + &std::fs::read_to_string("renderer/src/unified/sweep.wgsl")?;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("analytic visibility"),
            source: wgpu::ShaderSource::Wgsl(shader.into()),
        });
        let create = |entry| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: None,
                layout: None,
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let pipeline = create("integrate");
        let replay = create("replay");
        let mut offsets = Vec::<u32>::new();
        let mut runs = Vec::<[u32; 2]>::new();
        let mut light = Vec::<[f32; 4]>::new();
        assert!(scene.height <= 255);
        for z in 0..scene.side {
            for x in 0..scene.side {
                let col = scene.column(x, z);
                let top = col.first().map_or(0, |r| r.top as u32);
                offsets.push(runs.len() as u32 | top << 24);
                for r in col {
                    runs.push([r.lo as u32 | (r.top as u32) << 8, r.lit]);
                }
            }
        }
        assert!(runs.len() < (1 << 24));
        for faces in &scene.palette {
            for c in faces {
                light.push(c.as_vec3().extend(1.).to_array());
            }
        }
        offsets.push(runs.len() as u32);
        let bytes = offsets.len() * 4 + runs.len() * 8 + light.len() * 16;
        let upload = |data: &[u8]| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents: data,
                usage: wgpu::BufferUsages::STORAGE,
            })
        };
        let cols = upload(bytemuck::cast_slice(&offsets));
        let spans = upload(bytemuck::cast_slice(&runs));
        let lit = upload(bytemuck::cast_slice(&light));
        let alloc = |size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        use wgpu::BufferUsages as B;
        let params = alloc(80, B::COPY_DST | B::UNIFORM);
        let output = alloc(192 * 192 * 16, B::COPY_SRC | B::STORAGE);
        let read = alloc(output.size(), B::COPY_DST | B::MAP_READ);
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[&params, &cols, &spans, &lit, &output]
                .into_iter()
                .enumerate()
                .map(|(i, b)| wgpu::BindGroupEntry {
                    binding: i as u32,
                    resource: b.as_entire_binding(),
                })
                .collect::<Vec<_>>(),
        });
        Ok(Self {
            device,
            queue,
            params,
            output,
            read,
            pipeline,
            replay,
            lit,
            bind,
            side: scene.side,
            height: scene.height,
            name: info.name,
            bytes,
        })
    }

    pub fn dispatch(&self, cam: Camera, n: usize, capture: bool) -> Result<Option<Frame>> {
        assert!(n <= 192);
        let row = |v: DVec3| v.as_vec3().extend(0.).to_array();
        let params = [
            row(cam.eye),
            row(cam.x),
            row(cam.down),
            row(cam.z),
            [n as f32, self.side as f32, self.height as f32, 0.],
        ];
        self.submit(&self.pipeline, &self.bind, params, n, capture)
    }

    pub fn upload(&self, cache: &sweep::Cache<'_>) -> wgpu::BindGroup {
        let (roots, edges) = cache.packed();
        let upload = |contents: &[u8]| {
            self.device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: None,
                    contents,
                    usage: wgpu::BufferUsages::STORAGE,
                })
        };
        let ids = upload(bytemuck::cast_slice(roots));
        let lines = upload(bytemuck::cast_slice(&edges));
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.replay.get_bind_group_layout(0),
            entries: &[&self.params, &ids, &lines, &self.lit, &self.output]
                .into_iter()
                .enumerate()
                .map(|(i, b)| wgpu::BindGroupEntry {
                    binding: i as u32,
                    resource: b.as_entire_binding(),
                })
                .collect::<Vec<_>>(),
        });
        self.device.poll(wgpu::Maintain::Wait);
        bind
    }

    pub fn cached(
        &self,
        bind: &wgpu::BindGroup,
        n: usize,
        t: f64,
        capture: bool,
    ) -> Result<Option<Frame>> {
        assert!(n <= 192 && (0.0..=1.0).contains(&t));
        let mut params = [[0.; 4]; 5];
        params[4] = [n as f32, 0., 0., t as f32];
        self.submit(&self.replay, bind, params, n, capture)
    }

    fn submit(
        &self,
        pipeline: &wgpu::ComputePipeline,
        bind: &wgpu::BindGroup,
        params: [[f32; 4]; 5],
        n: usize,
        capture: bool,
    ) -> Result<Option<Frame>> {
        self.queue
            .write_buffer(&self.params, 0, bytemuck::cast_slice(&params));
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bind, &[]);
            let groups = n.div_ceil(8) as u32;
            pass.dispatch_workgroups(groups, groups, 1);
        }
        let len = (n * n * 16) as u64;
        if capture {
            encoder.copy_buffer_to_buffer(&self.output, 0, &self.read, 0, len);
        }
        self.queue.submit(Some(encoder.finish()));
        if !capture {
            self.device.poll(wgpu::Maintain::Wait);
            return Ok(None);
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let slice = self.read.slice(..len);
        slice.map_async(wgpu::MapMode::Read, move |s| {
            let _ = tx.send(s);
        });
        self.device.poll(wgpu::Maintain::Wait);
        rx.recv()??;
        let mut frame = Frame::empty(n, n);
        {
            let bytes = slice.get_mapped_range();
            for (p, s) in frame
                .pixels
                .iter_mut()
                .zip(bytemuck::cast_slice::<_, [f32; 4]>(&bytes))
            {
                p.rgb = DVec3::new(s[0] as f64, s[1] as f64, s[2] as f64);
                p.area = s[3] as f64;
            }
        }
        self.read.unmap();
        Ok(Some(frame))
    }
}
