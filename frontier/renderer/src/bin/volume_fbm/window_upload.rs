// Transfer the entering X and Z strips, all alignment-dependent skip
// tags, ecology, and the ranked slot table. Retain the dense GPU layout
// so tracing never pays for a rank lookup. A cold load is one full X strip.
impl Grid {
    fn local_counts(&self) -> (u32, u32) {
        let header = self.map[0] as usize;
        (self.map[header], self.map[header + 1])
    }

    fn packet(&self, shift: Option<IVec3>) -> Vec<u32> {
        let d = shift
            .filter(|d| {
                d.y == 0 && d.x.unsigned_abs().saturating_add(d.z.unsigned_abs()) < SIDE as u32
            })
            .unwrap_or(IVec3::X * SIDE as i32);
        let sx = d.x.unsigned_abs() as usize;
        let sz = d.z.unsigned_abs() as usize;
        let x0 = if d.x < 0 { 0 } else { SIDE - sx };
        let z0 = if d.z < 0 { 0 } else { SIDE - sz };
        let n = SIDE * SIDE * layers();
        let strips = 9 + n.div_ceil(8);
        let climate = strips + ((sx + sz) * SIDE * layers()).div_ceil(2);
        let table = climate + self.density.len() - n;
        let mut packet = Vec::with_capacity(table + self.map.len());
        packet.extend([
            d.x as u32,
            d.z as u32,
            sx as u32,
            sz as u32,
            x0 as u32,
            z0 as u32,
            strips as u32,
            climate as u32,
            table as u32,
        ]);
        // 0=solid or mixed, 1..5=empty ancestors, 8=crown only.
        let pack = |words: &[u32]| {
            words.iter().enumerate().fold(0, |tags, (k, &word)| {
                let tag = (word >> 16 & 7) | (word >> 28 & 8);
                tags | (tag << (k * 4))
            })
        };
        let (groups, tail) = self.density[..n].as_chunks::<8>();
        packet.extend(groups.iter().map(|group| pack(group)));
        if !tail.is_empty() {
            packet.push(pack(tail));
        }
        debug_assert_eq!(packet.len(), strips);
        packet.resize(climate, 0);
        let raw: &mut [u16] = bytemuck::cast_slice_mut(&mut packet[strips..]);
        let mut start = 0;
        let mut emit = |values: &[u32]| {
            for (dest, &v) in raw[start..].iter_mut().zip(values) {
                *dest = v as u16;
            }
            start += values.len();
        };
        if sx != 0 {
            for row in self.density[..n].chunks_exact(SIDE) {
                emit(&row[x0..x0 + sx]);
            }
        }
        if sz != 0 {
            // Duplicating the corner makes both strips contiguous.
            for plane in self.density[..n].chunks_exact(SIDE * SIDE) {
                emit(&plane[z0 * SIDE..(z0 + sz) * SIDE]);
            }
        }
        packet.extend_from_slice(&self.density[n..]);
        packet.extend_from_slice(&self.map);
        packet
    }
    fn upload_local(&self, device: &wgpu::Device, shift: Option<IVec3>) -> Upload {
        if self.map.is_empty() {
            return self.upload(device);
        }
        let packet = self.packet(shift);
        Upload {
            grid: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Next terrain window"),
                usage: wgpu::BufferUsages::STORAGE,
                size: self.density.len() as u64 * 4,
                mapped_at_creation: false,
            }),
            slots: Some(
                device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("Terrain window update"),
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                    contents: bytemuck::cast_slice(&packet),
                }),
            ),
        }
    }
}
fn publish_shader() -> String {
    format!(
        "const COUNT:u32={}u;\n{}",
        SIDE * SIDE * layers(),
        include_str!("publish.wgsl")
    )
}

fn publish_pipeline(device: &wgpu::Device) -> wgpu::ComputePipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Terrain publication"),
        source: wgpu::ShaderSource::Wgsl(publish_shader().into()),
    });
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("Terrain publication"),
        module: &module,
        entry_point: Some("publish"),
        layout: None,
        compilation_options: Default::default(),
        cache: None,
    })
}
impl Upload {
    fn publish(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        pipeline: &wgpu::ComputePipeline,
        previous: Option<&wgpu::Buffer>,
        cache: &wgpu::Buffer,
        updates: u32,
    ) {
        let packet = self.slots.as_ref().unwrap();
        let next = &self.grid;
        // Only the small expansion list needs to be copied verbatim.
        let bytes = (u64::from(updates) + 2) * 4;
        let header = (SIDE * SIDE * layers()) as u64 * 4;
        encoder.copy_buffer_to_buffer(packet, packet.size() - bytes, cache, header, bytes);
        // On a cold publication the shader reads only the full X strip.
        let bindings = [packet, previous.unwrap_or(packet), next, cache];
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Terrain publication"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[0, 1, 2, 3].map(|binding| wgpu::BindGroupEntry {
                binding,
                resource: bindings[binding as usize].as_entire_binding(),
            }),
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("Terrain publication"),
            timestamp_writes: None,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(next.size().div_ceil(128 * 4) as u32, 1, 1);
    }
}
