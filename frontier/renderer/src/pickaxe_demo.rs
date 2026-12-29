use crate::pickaxe::{
    Lab, Pose, Rgb, Setup, Target, Voxel, DEFAULT_HANDLE_VOXELS, EDGE, HANDLE_VOXELS,
    PLAYER_STRENGTH,
};
use crate::Result;
use bytemuck::{Pod, Zeroable};
use glam::{IVec3, Vec3};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};
use wgpu::util::DeviceExt;
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::{ElementState, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{Window, WindowId},
};

const COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct View {
    eye: [f32; 4],
    forward: [f32; 4],
    right: [f32; 4],
    up: [f32; 4],
    count: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct Grid {
    origin: [f32; 4],
    inverse_rotation: [f32; 4],
    min: [i32; 4],
    size_offset: [u32; 4],
}

impl Grid {
    // Detached origins are supplied by falling_pose.wgsl. Store the exact
    // integer transform slot in the otherwise unused local origin.
    pub(crate) fn batched(mut self, slot: usize, offset: u32) -> Self {
        self.origin[0] = slot as f32;
        self.size_offset[3] += offset;
        self
    }

    // posed_grid replaces the local origin and rotation before intersection.
    // Two exact u16 halves keep arbitrary seeds away from float NaN patterns.
    pub(crate) fn placed_pigment(mut self, frame: Option<([i32; 3], u32)>) -> Self {
        if let Some(([x, y, z], seed)) = frame {
            self.origin[1] = (seed & 65535) as f32;
            self.origin[2] = (seed >> 16) as f32;
            self.inverse_rotation = [x as f32, y as f32, z as f32, 2.];
        }
        self
    }

    pub(crate) fn at_y(mut self, y: i32) -> Self {
        self.min[1] = y;
        self
    }

    pub(crate) fn with_offset(mut self, offset: u32) -> Self {
        self.size_offset[3] = offset;
        self
    }

    pub(crate) fn block(&self) -> (IVec3, [u32; 4]) {
        (IVec3::new(self.min[0],self.min[1],self.min[2]),self.size_offset)
    }
    pub(crate) fn address(&self, cell: IVec3) -> Option<usize> {
        let p = cell - IVec3::from_array([self.min[0], self.min[1], self.min[2]]);
        let [sx, sy, sz, start] = self.size_offset;
        if p.min_element() < 0 || p.x >= sx as i32 || p.y >= sy as i32 || p.z >= sz as i32 {
            return None;
        }
        Some((start + p.x as u32 + sx * (p.y as u32 + sy * p.z as u32)) as usize)
    }
    pub(crate) fn sample(&self, cell: IVec3, cells: &[u32]) -> u32 {
        self.address(cell).map_or(0,|i|cells[i])
    }


}

// A fracture can leave siblings with different brick coordinates and the
// same immutable native words. Keep geometry and placement independent.
#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
pub(crate) struct GridWords(Arc<Vec<u32>>);

impl std::ops::Deref for GridWords {
    type Target = Vec<u32>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for GridWords {
    fn deref_mut(&mut self) -> &mut Self::Target {
        Arc::make_mut(&mut self.0)
    }
}

#[derive(Default)]
pub(crate) struct Grids {
    pub(crate) grid: Vec<Grid>,
    pub(crate) cells: GridWords,
}

impl Grids {
    /// Encode a completely filled rectangular set of disjoint native bricks
    /// as one ray interval and a shared packed value. The shader still
    /// computes the exact integer cell. Used for immutable body uploads only.
    pub(crate) fn body_upload(&self) -> Option<Self> {
        if self.grid.len() >= 8
            && self.cells.len() >= 4096
            && crate::woodland_volume::render_option("FRONTIER_SOLID_INTERVALS", false)
        {
            let mut first = self.grid[0];
            let word = self.cells[0];
            if word != 0 && self.cells.iter().all(|&w| w == word) {
                let mut lo = IVec3::splat(i32::MAX);
                let mut hi = IVec3::splat(i32::MIN);
                let mut represented = 0usize;
                for grid in &self.grid {
                    let (p, [sx, sy, sz, _]) = grid.block();
                    represented = represented.checked_add((sx * sy * sz) as usize)?;
                    lo = lo.min(p);
                    hi = hi.max(p + IVec3::new(sx as i32, sy as i32, sz as i32));
                }
                let dims = (hi.as_i64vec3() - lo.as_i64vec3()).to_array();
                let volume = dims
                    .into_iter()
                    .try_fold(1usize, |v, n| v.checked_mul(n as usize));
                // Body grids own distinct bricks and have one slot per
                // address, including empty holes. Volume alone is insufficient.
                if volume == Some(represented) && represented >= 16384 && dims.iter().all(|&n| n <= 65536) {
                    first.min = lo.extend(1).to_array();
                    first.size_offset = [dims[0] as u32, dims[1] as u32, dims[2] as u32, 0];
                    return Some(Self {
                        grid: vec![first],
                        cells: GridWords(Arc::new(vec![word])),
                    });
                }
            }
        }
        self.shared_blocks()
    }

    /// Bricks retain their original transform, bounds, dimensions and order.
    /// Identical immutable payloads can share a GPU address, even if the
    /// bricks have different shapes. Slice equality checks every packed bit.
    pub(crate) fn shared_blocks(&self) -> Option<Self> {
        if self.grid.len() < 2 || self.cells.len() < 16384 {
            return None;
        }
        let mut unique = std::collections::HashMap::<&[u32], u32>::new();
        let mut packed = Self::default();
        let mut sources = Vec::new();
        // Compact terrain can repeat many different payloads, each with
        // its own boundary prefixes. Hash each addressed slice once.
        let shared = self.grid.windows(2).any(|w| w[0].size_offset[3] >= w[1].size_offset[3]);
        let mut prefixes = std::collections::HashMap::new();
        let mut count = 0usize;
        for &original in &self.grid {
            let mut g = original;
            let [x, y, z, address] = g.size_offset;
            let len = x * y * z;
            if shared {
                if let Some(&offset) = prefixes.get(&(address, len)) {
                    g.size_offset[3] = offset;
                    packed.grid.push(g);
                    continue;
                }
            }
            let words = &self.cells[address as usize..(address + len) as usize];
            g.size_offset[3] = *unique.entry(words).or_insert_with(|| {
                let offset = count as u32;
                sources.push(words);
                count += words.len();
                offset
            });
            // Distinct words can only accumulate. A low-redundancy body
            // can stop before hashing or copying the remaining bricks.
            if count > self.cells.len() / 2 {
                return None;
            }
            if shared {
                prefixes.insert((address, len), g.size_offset[3]);
            }
            packed.grid.push(g);
        }
        packed.cells.reserve_exact(count);
        for words in sources {
            packed.cells.extend_from_slice(words);
        }
        Some(packed)
    }

    pub(crate) fn push(
        &mut self,
        pose: Pose,
        edge: f32,
        voxels: impl Iterator<Item = Voxel> + Clone,
    ) {
        self.push_packed(pose, edge, voxels.map(|v| (v.cell, v.color.packed())));
    }

    pub(crate) fn push_packed(
        &mut self,
        pose: Pose,
        edge: f32,
        voxels: impl Iterator<Item = (IVec3, u32)> + Clone,
    ) {
        let Some((first, _)) = voxels.clone().next() else {
            return;
        };
        let (lo, hi) = voxels.clone().fold((first, first), |(lo, hi), (c, _)| {
            (lo.min(c), hi.max(c))
        });
        self.reserve_block(pose, edge, lo, hi);
        let [sx, sy, _, offset] = self.grid.last().unwrap().size_offset;
        let cells = &mut self.cells[..];
        for (cell, value) in voxels {
            let p = (cell - lo).as_uvec3();
            cells[(offset + p.x + sx * (p.y + sy * p.z)) as usize] = value;
        }
    }

    // The first 4096 words are an immutable, uniform brick. Any
    // rectangular sub-brick can read a prefix from the same storage.
    pub(crate) fn share_first_block(&mut self, edge:f32, lo:IVec3, hi:IVec3) {
        let size = (hi-lo+IVec3::ONE).as_uvec3();
        debug_assert!(size.max_element() <= 16 && self.cells.len() >= 4096);
        self.grid.push(Grid {
            origin: Vec3::ZERO.extend(edge).to_array(),
            inverse_rotation: glam::Quat::IDENTITY.to_array(),
            min: lo.extend(0).to_array(),
            size_offset: size.extend(0).to_array(),
        });
    }

    pub(crate) fn reserve_block(&mut self, pose: Pose, edge: f32, lo: IVec3, hi: IVec3) {
        let size = (hi - lo + IVec3::ONE).as_uvec3();
        let offset = self.cells.len();
        self.cells.resize(offset + (size.x * size.y * size.z) as usize, 0);
        self.grid.push(Grid {
            origin: pose.position.extend(edge).to_array(),
            inverse_rotation: pose.rotation.conjugate().to_array(),
            min: lo.extend(0).to_array(),
            size_offset: size.extend(offset as u32).to_array(),
        });
    }
}

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    view: wgpu::Buffer,
    grid: wgpu::Buffer,
    cells: wgpu::Buffer,
    bind: wgpu::BindGroup,
    bench: Grids,
    scene: Grids,
}

pub(crate) fn data_buffer(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Pickaxe voxel data"),
        size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::STORAGE,
        mapped_at_creation: false,
    })
}

impl Gpu {
    async fn new(
        instance: &wgpu::Instance,
        surface: Option<&wgpu::Surface<'_>>,
    ) -> Result<(wgpu::Adapter, wgpu::TextureFormat, Self)> {
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: surface,
                force_fallback_adapter: false,
            })
            .await
            .ok_or("No GPU for the pickaxe demo")?;
        eprintln!("Pickaxe demo adapter: {:?}", adapter.get_info());
        let format = surface
            .and_then(|surface| {
                surface
                    .get_capabilities(&adapter)
                    .formats
                    .into_iter()
                    .find(|format| format.is_srgb())
            })
            .unwrap_or(COLOR);
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor::default(), None)
            .await?;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Pickaxe native voxel ray caster"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(
                    include_str!("pickaxe_grid.wgsl"),
                    include_str!("pickaxe_demo.wgsl")
                )
                .into(),
            ),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Pickaxe surface"),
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
            depth_stencil: None,
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });
        let view = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Pickaxe view"),
            contents: bytemuck::bytes_of(&View::zeroed()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let grid = data_buffer(&device, 16 * size_of::<Grid>() as u64);
        let cells = data_buffer(&device, 4096 * size_of::<u32>() as u64);
        let bind = Self::bind(&device, &pipeline, [&view, &grid, &cells]);
        Ok((
            adapter,
            format,
            Self {
                device,
                queue,
                pipeline,
                view,
                grid,
                cells,
                bind,
                bench: Grids::default(),
                scene: Grids::default(),
            },
        ))
    }

    fn bind(
        device: &wgpu::Device,
        pipeline: &wgpu::RenderPipeline,
        buffers: [&wgpu::Buffer; 3],
    ) -> wgpu::BindGroup {
        let entries = std::array::from_fn::<_, 3, _>(|i| wgpu::BindGroupEntry {
            binding: i as u32,
            resource: buffers[i].as_entire_binding(),
        });
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Pickaxe view and voxel grids"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        })
    }

    fn prepare(&mut self, lab: &mut Lab, aspect: f32, azimuth: f32) {
        if std::mem::take(&mut lab.bench_changed) {
            self.bench.grid.clear();
            self.bench.cells.clear();
            self.bench.push(
                Pose::IDENTITY,
                EDGE,
                lab.terrain.voxels.iter().flatten().copied(),
            );
        }
        self.scene.grid.clear();
        self.scene.cells.clear();
        self.scene.grid.extend_from_slice(&self.bench.grid);
        self.scene.cells.extend_from_slice(&self.bench.cells);
        self.scene
            .push(lab.pose, EDGE, lab.tool.voxels.iter().flatten().copied());
        for body in &lab.loose {
            self.scene
                .push(body.grid_pose(), EDGE, body.voxels.iter().copied());
        }
        let mut resized = false;
        for (buffer, required) in [
            (&mut self.grid, size_of::<Grid>() * self.scene.grid.len()),
            (&mut self.cells, size_of::<u32>() * self.scene.cells.len()),
        ] {
            if required as u64 > buffer.size() {
                *buffer = data_buffer(&self.device, required.next_power_of_two() as u64);
                resized = true;
            }
        }
        if resized {
            self.bind = Self::bind(
                &self.device,
                &self.pipeline,
                [&self.view, &self.grid, &self.cells],
            );
        }
        self.queue
            .write_buffer(&self.grid, 0, bytemuck::cast_slice(&self.scene.grid));
        self.queue
            .write_buffer(&self.cells, 0, bytemuck::cast_slice(&self.scene.cells));

        let extra_reach = (lab.setup.handle_voxels - DEFAULT_HANDLE_VOXELS).max(0) as f32 * EDGE;
        let look = Vec3::new(0., 0.16, -0.43 - extra_reach * 0.7);
        let orbit_radius = 2.22 + extra_reach * 1.8;
        let eye = look
            + Vec3::new(
                azimuth.sin() * orbit_radius,
                0.88,
                -azimuth.cos() * orbit_radius,
            );
        let forward = (look - eye).normalize();
        let right = forward.cross(Vec3::Y).normalize();
        let up = right.cross(forward);
        let half_fov = 0.39;
        let data = View {
            eye: eye.extend(0.).to_array(),
            forward: forward.extend(0.).to_array(),
            right: (right * half_fov * aspect).extend(0.).to_array(),
            up: (up * half_fov).extend(0.).to_array(),
            count: [self.scene.grid.len() as u32, 0, 0, 0],
        };
        self.queue
            .write_buffer(&self.view, 0, bytemuck::bytes_of(&data));
    }

    fn draw(&self, encoder: &mut wgpu::CommandEncoder, output: &wgpu::TextureView) {
        let mut pass = render_pass(encoder, output, wgpu::LoadOp::Clear(wgpu::Color::BLACK));
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind, &[]);
        pass.draw(0..3, 0..1);
    }

    fn capture(&mut self, path: &Path, lab: &mut Lab, size: [u32; 2]) -> Result<()> {
        let [width, height] = size;
        self.prepare(lab, width as f32 / height as f32, 0.93);
        let output = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Pickaxe demo capture"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: COLOR,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = output.create_view(&Default::default());
        let stride = (width * 4).next_multiple_of(256);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Pickaxe demo readback"),
            size: u64::from(stride) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        self.draw(&mut encoder, &view);
        encoder.copy_texture_to_buffer(
            output.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(stride),
                    rows_per_image: Some(height),
                },
            },
            output.size(),
        );
        self.queue.submit(Some(encoder.finish()));
        let slice = buffer.slice(..);
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        slice.map_async(wgpu::MapMode::Read, move |status| {
            let _ = tx.send(status);
        });
        self.device.poll(wgpu::Maintain::Wait);
        rx.recv()??;
        let mapped = slice.get_mapped_range();
        let pixels: Vec<u8> = mapped
            .chunks_exact(stride as usize)
            .flat_map(|row| row[..width as usize * 4].iter().copied())
            .collect();
        let mut png = png::Encoder::new(std::fs::File::create(path)?, width, height);
        png.set_color(png::ColorType::Rgba);
        png.set_depth(png::BitDepth::Eight);
        png.write_header()?.write_image_data(&pixels)?;
        Ok(())
    }
}

fn render_pass<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    output: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("Pickaxe demo"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: output,
            resolve_target: None,
            ops: wgpu::Operations {
                load,
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    })
}

struct WindowState {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    gpu: Gpu,
    egui: egui::Context,
    input: egui_winit::State,
    painter: egui_wgpu::Renderer,
    last: Instant,
    timeline: crate::physics::Clock,
    accumulator: f32,
    angle: f32,
}

impl WindowState {
    fn new(el: &ActiveEventLoop, size: [u32; 2]) -> Result<Self> {
        let window = Arc::new(
            el.create_window(
                Window::default_attributes()
                    .with_title("Frontier · Voxel pickaxe lab")
                    .with_inner_size(PhysicalSize::new(size[0], size[1]))
                    .with_min_inner_size(PhysicalSize::new(640, 480)),
            )?,
        );
        let instance = wgpu::Instance::default();
        let surface = instance.create_surface(window.clone())?;
        let (adapter, format, gpu) = pollster::block_on(Gpu::new(&instance, Some(&surface)))?;
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .ok_or("No surface configuration for pickaxe demo")?;
        config.format = format;
        surface.configure(&gpu.device, &config);
        let egui = egui::Context::default();
        egui.set_visuals(egui::Visuals::dark());
        let input = egui_winit::State::new(
            egui.clone(),
            egui::ViewportId::ROOT,
            &*window,
            Some(window.scale_factor() as f32),
            window.theme(),
            Some(4096),
        );
        let painter = egui_wgpu::Renderer::new(&gpu.device, format, None, 1, false);
        Ok(Self {
            window,
            surface,
            config,
            gpu,
            egui,
            input,
            painter,
            last: Instant::now(),
            timeline: Default::default(),
            accumulator: 0.,
            angle: 0.93,
        })
    }

    fn draw(&mut self, lab: &mut Lab) -> Result<()> {
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f32();
        self.last = now;
        for _ in 0..crate::physics::steps(&mut self.timeline, dt, crate::physics::TOOL, &mut self.accumulator, 0.1) {
            lab.tick();
        }

        let mut setup = lab.setup;
        let mut reset = false;
        let output = self
            .egui
            .run(self.input.take_egui_input(&self.window), |ctx| {
                egui::Window::new("Voxel pickaxe")
                    .anchor(egui::Align2::LEFT_TOP, [12., 12.])
                    .resizable(false)
                    .collapsible(false)
                    .show(ctx, |ui| {
                        ui.label("Hold left mouse to wind up. Release to swing.");
                        ui.add_space(6.);
                        for (name, color) in [
                            ("Head", &mut setup.head),
                            ("Handle", &mut setup.handle),
                            ("Front layer", &mut setup.surface),
                            ("Backing", &mut setup.backing),
                        ] {
                            ui.horizontal(|ui| {
                                reset |= ui.color_edit_button_srgb(&mut color.0).changed();
                                ui.label(format!("{name} · {:.0} N per face", color.strength()));
                            });
                        }
                        ui.horizontal(|ui| {
                            for (label, color) in [
                                ("All red", Rgb::RED),
                                ("All gray", Rgb::GRAY),
                                ("All white", Rgb::WHITE),
                            ] {
                                if ui.button(label).clicked() {
                                    setup.head = color;
                                    setup.handle = color;
                                    reset = true;
                                }
                            }
                        });
                        egui::ComboBox::from_label("Target")
                            .selected_text(setup.target.name())
                            .show_ui(ui, |ui| {
                                for target in
                                    [Target::Layered, Target::Bare, Target::Lip, Target::White]
                                {
                                    reset |= ui
                                        .selectable_value(&mut setup.target, target, target.name())
                                        .changed();
                                }
                            });
                        reset |= ui
                            .add(
                                egui::Slider::new(&mut setup.handle_voxels, HANDLE_VOXELS)
                                    .text("Handle length")
                                    .suffix(" voxels"),
                            )
                            .changed();
                        ui.add(
                            egui::Slider::new(&mut setup.player_strength, PLAYER_STRENGTH)
                                .text("Player strength")
                                .step_by(0.05)
                                .fixed_decimals(2)
                                .suffix("×"),
                        );
                        ui.add(
                            egui::Slider::new(&mut self.angle, -1.40..=1.40)
                                .text("View angle")
                                .show_value(false),
                        );
                        reset |= ui.button("Reset (R)").clicked();
                        ui.separator();
                        ui.label(format!("Pick mass {:.1} kg", lab.tool_mass()));
                        ui.label(format!(
                            "Bonds broken   Tool {}  ·  Target {}",
                            lab.stats.broken_tool, lab.stats.broken_terrain
                        ));
                        ui.label(format!(
                            "Loose pieces {}  ·  Resting {}",
                            lab.loose.len(),
                            lab.resting()
                        ));
                        if lab.stats.impacts > 0 {
                            ui.label(format!(
                                "First hit {:.1} m/s · {:.0} ms",
                                lab.stats.first_impact_speed,
                                1000. * lab.stats.first_impact_time,
                            ));
                            ui.label(format!(
                                "Swing energy {:.0} J · Twist peak {:.1} rad/s",
                                lab.stats.first_impact_energy, lab.stats.max_twist,
                            ));
                        }
                    });
            });
        if reset {
            *lab = Lab::new(setup);
        } else {
            lab.setup.player_strength = setup.player_strength;
        }
        self.input
            .handle_platform_output(&self.window, output.platform_output);
        for (id, delta) in &output.textures_delta.set {
            self.painter
                .update_texture(&self.gpu.device, &self.gpu.queue, *id, delta);
        }
        let jobs = self.egui.tessellate(output.shapes, output.pixels_per_point);
        let frame = match self.surface.get_current_texture() {
            Ok(frame) => frame,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                self.surface.configure(&self.gpu.device, &self.config);
                return Ok(());
            }
            Err(wgpu::SurfaceError::Timeout) => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [self.config.width, self.config.height],
            pixels_per_point: output.pixels_per_point,
        };
        self.gpu.prepare(
            lab,
            self.config.width as f32 / self.config.height as f32,
            self.angle,
        );
        let view = frame.texture.create_view(&Default::default());
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        self.gpu.draw(&mut encoder, &view);
        let callbacks = self.painter.update_buffers(
            &self.gpu.device,
            &self.gpu.queue,
            &mut encoder,
            &jobs,
            &screen,
        );
        {
            let pass = render_pass(&mut encoder, &view, wgpu::LoadOp::Load);
            self.painter
                .render(&mut pass.forget_lifetime(), &jobs, &screen);
        }
        self.gpu
            .queue
            .submit(callbacks.into_iter().chain([encoder.finish()]));
        frame.present();
        for id in &output.textures_delta.free {
            self.painter.free_texture(id);
        }
        Ok(())
    }
}

struct App {
    lab: Lab,
    size: [u32; 2],
    state: Option<WindowState>,
    error: Option<String>,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.state.is_some() {
            return;
        }
        match WindowState::new(event_loop, self.size) {
            Ok(state) => {
                state.window.request_redraw();
                self.state = Some(state);
            }
            Err(err) => {
                self.error = Some(err.to_string());
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(state) = &mut self.state else { return };
        let response = state.input.on_window_event(&state.window, &event);
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Focused(false) => self.lab.cancel(),
            WindowEvent::Resized(size) if size.width != 0 && size.height != 0 => {
                state.config.width = size.width;
                state.config.height = size.height;
                state.surface.configure(&state.gpu.device, &state.config);
            }
            WindowEvent::MouseInput {
                button: MouseButton::Left,
                state: ElementState::Pressed,
                ..
            } if !response.consumed => self.lab.hold(),
            WindowEvent::MouseInput {
                button: MouseButton::Left,
                state: ElementState::Released,
                ..
            } => self.lab.release(),
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed && !event.repeat =>
            {
                match event.physical_key {
                    PhysicalKey::Code(KeyCode::Escape) => event_loop.exit(),
                    PhysicalKey::Code(KeyCode::KeyR) if !response.consumed => {
                        self.lab = Lab::new(self.lab.setup)
                    }
                    _ => (),
                }
            }
            WindowEvent::RedrawRequested => {
                if let Err(err) = state.draw(&mut self.lab) {
                    self.error = Some(err.to_string());
                    event_loop.exit();
                }
                state.window.request_redraw();
            }
            _ => {}
        }
    }
}

pub(crate) fn run(mut args: impl Iterator<Item = String>) -> Result<()> {
    let mut setup = Setup::default();
    let mut size = [1152, 720];
    let mut capture = None::<PathBuf>;
    let mut simulate = None;
    while let Some(flag) = args.next() {
        if flag == "--help" {
            println!("--pickaxe-demo [--head RRGGBB] [--handle RRGGBB] [--surface RRGGBB] [--backing RRGGBB]\n  [--target layered|gray|lip|white] [--handle-voxels 6..18] [--player-strength 0.25..3]\n  [--width PIXELS --height PIXELS] [--simulate TICKS] [--capture PNG]");
            return Ok(());
        }
        let value = args.next().ok_or_else(|| format!("{flag} needs a value"))?;
        match flag.as_str() {
            "--head" => setup.head = Rgb::parse(&value)?,
            "--handle" => setup.handle = Rgb::parse(&value)?,
            "--handle-voxels" => setup.handle_voxels = value.parse()?,
            "--player-strength" => setup.player_strength = value.parse()?,
            "--surface" => setup.surface = Rgb::parse(&value)?,
            "--backing" => setup.backing = Rgb::parse(&value)?,
            "--target" => {
                setup.target = match value.as_str() {
                    "layered" => Target::Layered,
                    "gray" => Target::Bare,
                    "lip" => Target::Lip,
                    "white" => Target::White,
                    _ => return Err("--target needs layered, gray, lip, or white".into()),
                }
            }
            "--width" => size[0] = value.parse()?,
            "--height" => size[1] = value.parse()?,
            "--capture" => capture = Some(value.into()),
            "--simulate" => simulate = Some(value.parse::<u32>()?),
            _ => return Err(format!("Unknown pickaxe demo option {flag}").into()),
        }
    }
    if size.iter().any(|value| !(1..=4096).contains(value)) {
        return Err("Pickaxe demo dimensions must be in 1..=4096".into());
    }
    if !HANDLE_VOXELS.contains(&setup.handle_voxels) {
        return Err("--handle-voxels must be in 6..=18".into());
    }
    if !PLAYER_STRENGTH.contains(&setup.player_strength) {
        return Err("--player-strength must be in 0.25..=3".into());
    }
    let mut lab = Lab::new(setup);
    if let Some(ticks) = simulate {
        let count = lab.voxel_count();
        let pick_mass = lab.tool_mass();
        lab.hold();
        for _ in 0..100 {
            lab.tick();
        }
        lab.release();
        let mut total = 0.;
        let mut peak = 0.0_f64;
        for _ in 0..ticks {
            let start = Instant::now();
            lab.tick();
            let ms = start.elapsed().as_secs_f64() * 1000.;
            total += ms;
            peak = peak.max(ms);
        }
        let mut ids: Vec<_> = lab.loose.iter().map(|piece| piece.id).collect();
        ids.sort_unstable();
        println!(
            "target={} handle_voxels={} player_strength={:.2} pick_mass_kg={pick_mass:.2} impacts={} first_hit_mps={:.2} first_hit_ms={:.1} first_hit_j={:.1} tool_bonds={} target_bonds={} detached_target_voxels={} loose={} resting={} twist_rad_s={:.2} backing_peak_mps={:.2} voxel_count={}/{} physics_ms_total={total:.2} peak_tick_ms={peak:.2} piece_ids={ids:?}",
            setup.target.name(), setup.handle_voxels, setup.player_strength, lab.stats.impacts, lab.stats.first_impact_speed,
            1000. * lab.stats.first_impact_time, lab.stats.first_impact_energy, lab.stats.broken_tool, lab.stats.broken_terrain,
            lab.stats.removed_terrain, lab.loose.len(), lab.resting(), lab.stats.max_twist, lab.stats.backing_impact_speed, lab.voxel_count(), count,
        );
        if lab.voxel_count() != count {
            return Err("Pickaxe demo lost or duplicated voxels".into());
        }
    }
    if let Some(path) = capture {
        let instance = wgpu::Instance::default();
        let (_, _, mut gpu) = pollster::block_on(Gpu::new(&instance, None))?;
        return gpu.capture(&path, &mut lab, size);
    }
    if simulate.is_none() {
        let mut app = App {
            lab,
            size,
            state: None,
            error: None,
        };
        EventLoop::new()?.run_app(&mut app)?;
        if let Some(error) = app.error {
            return Err(error.into());
        }
    }
    Ok(())
}
