use crate::{
    aircraft_shadow::AircraftShadow,
    mining::Mining,
    pickaxe_demo::{data_buffer, Grid, Grids},
    rolling_woodland_shadow::ShadowProjection,
    Camera,
};
use bytemuck::{Pod, Zeroable};
use glam::{DVec3, Vec3};
use std::time::Instant;
use wgpu::util::DeviceExt;

#[path = "falling_shadow.rs"]
mod falling_shadow;

// Body cells are immutable. Separate bindings keep detached structures out of
// the small, frequently updated pickaxe and fracture buffers.
struct BodyBuffers {
    ids: Vec<u64>,
    pose: wgpu::Buffer,
    bind: wgpu::BindGroup,
    visible: bool,
    caster: bool,
    poses: Vec<[[f32; 4]; 3]>,
    shadow: Option<wgpu::BindGroup>,
    count: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct View {
    clip: [[f32; 4]; 4],
    forward: [f32; 4],
    right: [f32; 4],
    up: [f32; 4],
    light: [f32; 4],
    sky: [f32; 4],
    terrain_sun: [f32; 4],
    eye: [[f32; 4]; 2],
}

pub struct Display {
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    grid: wgpu::Buffer,
    cells: wgpu::Buffer,
    bind: wgpu::BindGroup,
    grids: Grids,
    bodies: Vec<BodyBuffers>,
    held_pose: wgpu::Buffer,
    eye: [[f32; 4]; 2],
    receiver: wgpu::BindGroup,
    shadows: Option<falling_shadow::Shadows>,
    pose_revision: u64,
    pub samples: u32,
}

impl Display {
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        samples: u32,
        receiver: Option<&AircraftShadow>,
    ) -> Self {
        let cuts = crate::woodland_volume::render_option("FRONTIER_CUT_LIGHT", false);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Native held pick and loose voxel grids"),
            source: wgpu::ShaderSource::Wgsl(crate::voxel_shader(
                concat!(
                    "const ROLLING_WATER_GROUP:u32=1u;\n",
                    include_str!("rolling_woodland_shadow.wgsl"),
                    include_str!("outdoor_sun.wgsl"),
                    include_str!("pickaxe_grid.wgsl"),
                    include_str!("falling_pose.wgsl"),
                    include_str!("game_mining.wgsl"),
                )
                .replace(
                    "const FRESH_ROCK=false;",
                    &format!("const FRESH_ROCK={cuts};"),
                ),
            )),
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
        let held_pose = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Camera-local mining grid mode"),
            contents: &[0; 48],
            usage: wgpu::BufferUsages::STORAGE,
        });
        let bind = Self::bind(device, &pipeline, [&uniform, &grid, &cells, &held_pose]);
        let dummy;
        let lighting = match receiver {
            Some(shadow) => shadow,
            None => {
                dummy = AircraftShadow::with_size(device, 1);
                &dummy
            }
        };
        let receiver = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Detached body woodland illumination"),
            layout: &pipeline.get_bind_group_layout(1),
            entries: &lighting.bindings_at(25),
        });
        Self {
            receiver,
            shadows: None,
            pose_revision: 0,
            pipeline,
            uniform,
            grid,
            cells,
            bind,
            grids: Grids::default(),
            bodies: Vec::new(),
            held_pose,
            eye: [[0.; 4]; 2],
            samples,
        }
    }

    fn bind(
        device: &wgpu::Device,
        pipeline: &wgpu::RenderPipeline,
        buffers: [&wgpu::Buffer; 4],
    ) -> wgpu::BindGroup {
        let entries: [_; 4] = std::array::from_fn(|i| wgpu::BindGroupEntry {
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
        vessel: Option<&Mining>,
        camera: Camera,
        aspect: f32,
        active: bool,
        now: Instant,
        receiver: Option<&AircraftShadow>,
    ) {
        self.eye = split_position(camera.position);
        // Keep stable vessel slots as the number of loose bodies changes.
        let extra = vessel.map_or(&[][..], |v| v.detached.as_slice());
        let bodies: Vec<_> = extra
            .iter()
            .chain(&mining.detached)
            .chain(mining.rotor_models())
            .chain(mining.creature_models())
            .collect();
        let count = bodies.len();
        if self.shadows.is_none() && count != 0 {
            self.shadows = receiver
                .filter(|r| r.texture.width() > 1)
                .map(|_| falling_shadow::Shadows::new(device));
        }
        // Group small immutable grids into a single draw and one transform
        // upload. Keep large bodies isolated so splitting one twig never
        // causes a large crown or vessel to be uploaded again.
        let mut index = 0;
        let mut first = 0;
        while first < count {
            let mut end = first;
            let mut words = 0;
            while end < count && end - first < 128 {
                let body = bodies[end];
                let size = body.upload.as_deref().unwrap_or(&body.grids).cells.len();
                if end != first && words + size > 65536 {
                    break;
                }
                words += size;
                end += 1;
            }
            let group = &bodies[first..end];
            first = end;
            if !self
                .bodies
                .get(index)
                .is_some_and(|gpu| gpu.ids.iter().copied().eq(group.iter().map(|b| b.id)))
            {
                let mut upload = Grids::default();
                let mut offsets = std::collections::HashMap::new();
                for (slot, body) in group.iter().enumerate() {
                    let src = body.upload.as_deref().unwrap_or(&body.grids);
                    // All source bodies stay alive for this upload. Identical
                    // shared allocations need one copy even with distinct poses.
                    let key = (src.cells.as_ptr(), src.cells.len());
                    let offset = *offsets.entry(key).or_insert_with(|| {
                        let offset = upload.cells.len() as u32;
                        upload.cells.extend_from_slice(&src.cells);
                        offset
                    });
                    upload
                        .grid
                        .extend(src.grid.iter().map(|g| g.batched(slot, offset)));
                }
                let cells = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("Detached body native voxel blocks"),
                    contents: bytemuck::cast_slice(&upload.cells),
                    usage: wgpu::BufferUsages::STORAGE,
                });
                let count = upload.grid.len();
                let grid = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("Immutable detached body native block bounds"),
                    contents: bytemuck::cast_slice(&upload.grid),
                    usage: wgpu::BufferUsages::STORAGE,
                });
                let pose = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("Detached body world transform"),
                    size: 48 * group.len() as u64,
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let bind = Self::bind(
                    device,
                    &self.pipeline,
                    [&self.uniform, &grid, &cells, &pose],
                );
                let shadow_bind = self.shadows.as_ref().map(|shadow| {
                    Self::bind(
                        device,
                        &shadow.pipeline,
                        [&shadow.uniform, &grid, &cells, &pose],
                    )
                });
                let buffers = BodyBuffers {
                    ids: group.iter().map(|b| b.id).collect(),
                    pose,
                    bind,
                    visible: false,
                    caster: false,
                    poses: vec![[[0.; 4]; 3]; group.len()],
                    shadow: shadow_bind,
                    count: count as u32,
                };
                if let Some(old) = self.bodies.get_mut(index) {
                    if old.caster {
                        self.pose_revision = self.pose_revision.wrapping_add(1);
                    }
                    *old = buffers;
                } else {
                    self.bodies.push(buffers);
                }
            }
            let gpu = &mut self.bodies[index];
            index += 1;
            gpu.visible = false;
            gpu.caster = false;
            let mut dirty = false;
            for (body, previous) in group.iter().zip(&mut gpu.poses) {
                let (visible, caster) = body.visibility(camera);
                gpu.visible |= visible;
                gpu.caster |= caster;
                let (pivot, rotation) = body.model_pose();
                let [mut high, mut low] = split_position(pivot);
                high[3] = 1.;
                low[3] = (visible as u8 + 2 * caster as u8) as f32;
                let pose = [high, low, rotation.conjugate().to_array()];
                if *previous != pose {
                    if caster || previous[1][3] >= 2. {
                        self.pose_revision = self.pose_revision.wrapping_add(1);
                    }
                    *previous = pose;
                    dirty = true;
                }
            }
            if dirty {
                queue.write_buffer(&gpu.pose, 0, bytemuck::cast_slice(&gpu.poses));
            }
        }
        if self.bodies.len() > index {
            self.bodies.truncate(index);
            self.pose_revision = self.pose_revision.wrapping_add(1);
        }
        self.grids.grid.clear();
        self.grids.cells.clear();
        mining.append_grids(camera, aspect, active, now, &mut self.grids);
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
                [&self.uniform, &self.grid, &self.cells, &self.held_pose],
            );
        }
        if !self.grids.grid.is_empty() {
            queue.write_buffer(&self.grid, 0, bytemuck::cast_slice(&self.grids.grid));
            queue.write_buffer(&self.cells, 0, bytemuck::cast_slice(&self.grids.cells));
        }
    }

    pub(crate) fn clear(&mut self) {
        if self.bodies.iter().any(|body| body.caster) {
            self.pose_revision = self.pose_revision.wrapping_add(1);
        }
        self.bodies.clear();
        self.grids.grid.clear();
        self.grids.cells.clear();
    }

    pub fn prepare(
        &self,
        queue: &wgpu::Queue,
        camera: Camera,
        aspect: f32,
        settings: Option<&crate::settings::VisualSettings>,
        submerged: bool,
    ) {
        if self.grids.grid.is_empty() && !self.bodies.iter().any(|body| body.visible) {
            return;
        }
        let forward = camera.direction();
        let right = forward.cross(camera.view_up()).normalize();
        let up = right.cross(forward);
        let half = (0.5 * camera.fov_y.to_radians()).tan();
        let uniform = View {
            eye: split_position(camera.position),
            clip: camera.matrix(camera.position, aspect).to_cols_array_2d(),
            forward: forward.extend(f32::from(submerged)).to_array(),
            right: (right * (half * aspect)).extend(0.).to_array(),
            up: (up * half).extend(0.).to_array(),
            light: settings
                .map_or(Vec3::Y, |s| s.light_direction())
                .extend(0.)
                .to_array(),
            terrain_sun: settings
                .map_or(Vec3::Y, |s| s.terrain_light_direction())
                .extend(0.)
                .to_array(),
            sky: settings.map_or([0., 1., 1., 0.], |s| {
                [
                    s.overcast,
                    s.light_tints.sunlight,
                    s.light_tints.shadow,
                    f32::from(s.beauty),
                ]
            }),
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
    }

    #[cfg(test)]
    pub(crate) fn shadow_samples(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        receiver: &AircraftShadow,
    ) -> usize {
        self.shadows
            .as_ref()
            .map_or(0, |s| s.changed_depth_samples(device, queue, receiver))
    }

    pub(crate) fn needs_static_shadow(&self) -> bool {
        self.shadows
            .as_ref()
            .is_some_and(|s| s.pose_revision.get().is_none())
            && self.bodies.iter().any(|b| b.caster)
    }

    fn casters(&self) -> impl Iterator<Item = (&wgpu::BindGroup, u32)> + Clone {
        self.bodies
            .iter()
            .filter(|b| b.caster)
            .filter_map(|b| b.shadow.as_ref().map(|bind| (bind, b.count)))
    }

    pub(crate) fn earth_shadows(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        projection: ShadowProjection,
        receiver: &AircraftShadow,
    ) -> bool {
        let Some(shadow) = &self.shadows else {
            return false;
        };
        let casters = self.casters();
        if casters.clone().next().is_none() {
            return false;
        }
        shadow.draw(
            queue,
            encoder,
            projection,
            receiver,
            self.eye,
            casters,
            wgpu::LoadOp::Clear(1.),
        );
        true
    }

    pub(crate) fn encode_shadows(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        projection: ShadowProjection,
        receiver: &AircraftShadow,
        refreshed: bool,
    ) {
        if let Some(shadow) = &self.shadows {
            shadow.compose(
                queue,
                encoder,
                projection,
                receiver,
                refreshed,
                self.pose_revision,
                self.eye,
                self.casters(),
            );
        }
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if !self.grids.grid.is_empty() {
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(1, &self.receiver, &[]);
            pass.set_bind_group(0, &self.bind, &[]);
            pass.draw(0..6, 0..self.grids.grid.len() as u32);
        }
        for body in self.bodies.iter().filter(|body| body.visible) {
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(1, &self.receiver, &[]);
            pass.set_bind_group(0, &body.bind, &[]);
            pass.draw(0..6, 0..body.count);
        }
    }
}

// Each component of the high part is exactly representable on the GPU. The
// residual preserves sub-voxel camera motion far from the world origin.
fn split_position(point: DVec3) -> [[f32; 4]; 2] {
    let high = point.as_vec3();
    [
        high.extend(0.).to_array(),
        (point - high.as_dvec3()).as_vec3().extend(0.).to_array(),
    ]
}
