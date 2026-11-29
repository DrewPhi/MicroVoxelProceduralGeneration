//! Screen tile visibility for overlapping opaque native plant bounds.
use super::{buffer, AircraftShadow};
use std::cell::Cell;

const TILE: u32 = 32;
const HEADER: u64 = 4160;
const MAX_TILES: u32 = 4096;
const BIN_CAPACITY: u64 = 256;
const TABLE_BYTES: u64 = 4 * (HEADER + MAX_TILES as u64 * BIN_CAPACITY);
const RESULT_BYTES: u64 = 12 * crate::native_lattice::MAX_COMPUTE_PIXELS as u64;

pub(super) struct FloraVisibility {
    dispatch: wgpu::ComputePipeline,
    estimate: Option<wgpu::ComputePipeline>,
    choose: wgpu::ComputePipeline,
    scatter: wgpu::ComputePipeline,
    sort: wgpu::ComputePipeline,
    finish: wgpu::ComputePipeline,
    trace: wgpu::ComputePipeline,
    raster: wgpu::RenderPipeline,
    fallback: wgpu::RenderPipeline,
    table: wgpu::Buffer,
    dispatch_args: wgpu::Buffer,
    fallback_args: wgpu::Buffer,
    results: wgpu::Buffer,
    compute_binds: Option<[wgpu::BindGroup; 6]>,
    estimate_bind: Option<wgpu::BindGroup>,
    render_binds: Option<[wgpu::BindGroup; 2]>,
    active: Cell<bool>,
}

fn screen_results(device: &wgpu::Device, pixels: u32) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("nearest original plant voxels"),
        size: 12 * u64::from(pixels),
        usage: wgpu::BufferUsages::STORAGE,
        mapped_at_creation: false,
    })
}

fn result_pixels(extent: [u32; 2]) -> u32 {
    if extent[0].saturating_mul(extent[1]) > crate::native_lattice::MAX_COMPUTE_PIXELS {
        return 1;
    }
    crate::native_lattice::screen_allocation(extent, crate::native_lattice::MAX_COMPUTE_PIXELS)
}

impl FloraVisibility {
    pub(super) fn reserve_screen(&mut self, device: &wgpu::Device, extent: [u32; 2]) -> bool {
        let needed = result_pixels(extent);
        if 12 * u64::from(needed) <= self.results.size() {
            return false;
        }
        self.results = screen_results(device, needed.next_power_of_two());
        self.active.set(false);
        true
    }

    pub(super) fn supported(device: &wgpu::Device) -> bool {
        RESULT_BYTES <= u64::from(device.limits().max_storage_buffer_binding_size)
            && RESULT_BYTES <= device.limits().max_buffer_size
    }

    pub(super) fn new(
        device: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        format: wgpu::TextureFormat,
        constants: &std::collections::HashMap<String, f64>,
        extent: [u32; 2],
        depth_tiles_available: bool,
    ) -> Self {
        let empty = std::collections::HashMap::new();
        let compute = |name, constants| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(name),
                layout: None,
                module: shader,
                entry_point: Some(name),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants,
                    ..Default::default()
                },
                cache: None,
            })
        };
        let graphics = |vertex, entry| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: None,
                vertex: wgpu::VertexState {
                    module: shader,
                    entry_point: Some(vertex),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: shader,
                    entry_point: Some(entry),
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants,
                        ..Default::default()
                    },
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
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
            })
        };
        let storage = |label, size, extra| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::STORAGE | extra,
                mapped_at_creation: false,
            })
        };
        let gate = std::env::var("FRONTIER_FLORA_WORK_GATE")
            .ok()
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(200)
            .min(1000);
        let selection =
            std::collections::HashMap::from([("FLORA_OVERDRAW_GATE".to_owned(), f64::from(gate))]);
        let masks = depth_tiles_available
            && std::env::var_os("FRONTIER_FLORA_BIN_MASKS").is_some_and(|v| v == "1");
        let mask_constants = std::collections::HashMap::from([("FLORA_BIN_MASKS".to_owned(), f64::from(masks))]);
        let mut trace_constants = constants.clone();
        trace_constants.extend(mask_constants.clone());
        Self {
            dispatch: compute("flora_bin_dispatch", &empty),
            estimate: (gate > 0).then(|| compute("flora_estimate", &selection)),
            choose: compute("flora_bin_choose", &selection),
            scatter: compute("flora_bin_scatter", &empty),
            sort: compute("flora_bin_sort", &mask_constants),
            finish: compute("flora_bin_fallback_args", &empty),
            trace: compute("flora_bin_trace", &trace_constants),
            raster: graphics("rolling_triangle", "flora_scene_tile_result"),
            fallback: graphics("flora_vertex", "flora_scene_tile_fallback"),
            table: storage(
                "exact plant screen bins",
                TABLE_BYTES + if masks { 4 * u64::from(MAX_TILES) * BIN_CAPACITY } else { 0 },
                wgpu::BufferUsages::COPY_DST,
            ),
            dispatch_args: storage(
                "plant tile dispatch arguments",
                48,
                wgpu::BufferUsages::INDIRECT,
            ),
            fallback_args: storage(
                "plant draw arguments by execution path",
                48,
                wgpu::BufferUsages::INDIRECT,
            ),
            results: screen_results(device, result_pixels(extent)),
            compute_binds: None,
            estimate_bind: None,
            render_binds: None,
            active: Cell::new(false),
        }
    }

    pub(super) fn publish(
        &mut self,
        device: &wgpu::Device,
        view: &wgpu::Buffer,
        lattice: &wgpu::Buffer,
        terrain: &wgpu::Buffer,
        native_view: &wgpu::Buffer,
        instances: &wgpu::Buffer,
        draw: &wgpu::Buffer,
        atlas: &wgpu::Buffer,
        edits: &wgpu::Buffer,
        receiver: &AircraftShadow,
        depth_tiles: &wgpu::Buffer,
    ) {
        let compute = |pipe: &wgpu::ComputePipeline, entries: &[wgpu::BindGroupEntry<'_>]| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("exact plant tile compute resources"),
                layout: &pipe.get_bind_group_layout(0),
                entries,
            })
        };
        self.compute_binds = Some([
            compute(
                &self.dispatch,
                &[buffer(44, draw), buffer(68, &self.dispatch_args)],
            ),
            compute(
                &self.choose,
                &[
                    buffer(0, view),
                    buffer(64, &self.table),
                    buffer(68, &self.dispatch_args),
                ],
            ),
            compute(
                &self.scatter,
                &[
                    buffer(0, view),
                    buffer(43, instances),
                    buffer(44, draw),
                    buffer(64, &self.table),
                ],
            ),
            compute(
                &self.sort,
                &[
                    buffer(0, view),
                    buffer(43, instances),
                    buffer(53, depth_tiles),
                    buffer(64, &self.table),
                ],
            ),
            compute(
                &self.finish,
                &[
                    buffer(44, draw),
                    buffer(64, &self.table),
                    buffer(69, &self.fallback_args),
                ],
            ),
            compute(
                &self.trace,
                &[
                    buffer(0, view),
                    buffer(32, lattice),
                    buffer(38, terrain),
                    buffer(41, atlas),
                    buffer(43, instances),
                    buffer(45, edits),
                    buffer(65, &self.table),
                    buffer(66, &self.results),
                ],
            ),
        ]);
        self.estimate_bind = self.estimate.as_ref().map(|pipe| {
            compute(
                pipe,
                &[
                    buffer(0, view),
                    buffer(43, instances),
                    buffer(44, draw),
                    buffer(64, &self.table),
                ],
            )
        });
        fn render<'a>(
            device: &wgpu::Device,
            pipe: &wgpu::RenderPipeline,
            mut entries: Vec<wgpu::BindGroupEntry<'a>>,
            receiver: &'a AircraftShadow,
        ) -> wgpu::BindGroup {
            entries.extend(receiver.bindings_at(crate::rolling_woodland_shadow::BINDING));
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("exact plant tile color resources"),
                layout: &pipe.get_bind_group_layout(0),
                entries: &entries,
            })
        }
        self.render_binds = Some([
            render(
                device,
                &self.raster,
                vec![
                    buffer(0, view),
                    buffer(9, native_view),
                    buffer(32, lattice),
                    buffer(43, instances),
                    buffer(67, &self.results),
                ],
                receiver,
            ),
            render(
                device,
                &self.fallback,
                vec![
                    buffer(0, view),
                    buffer(9, native_view),
                    buffer(32, lattice),
                    buffer(38, terrain),
                    buffer(41, atlas),
                    buffer(43, instances),
                    buffer(45, edits),
                    buffer(65, &self.table),
                    buffer(67, &self.results),
                ],
                receiver,
            ),
        ]);
    }

    pub(super) fn encode(&self, encoder: &mut wgpu::CommandEncoder, size: [u32; 2]) {
        let [bins_x, bins_y] = size.map(|x| x.div_ceil(TILE));
        self.active.set(false);
        if size[0].saturating_mul(size[1]) > crate::native_lattice::MAX_COMPUTE_PIXELS
            || bins_x.saturating_mul(bins_y) > MAX_TILES
        {
            return;
        }
        let Some(binds) = &self.compute_binds else {
            return;
        };
        encoder.clear_buffer(&self.table, 0, Some(HEADER * 4));
        let stages = [
            (Some(&self.dispatch), Some(&binds[0]), None),
            (self.estimate.as_ref(), self.estimate_bind.as_ref(), Some(0)),
            (Some(&self.choose), Some(&binds[1]), None),
            (Some(&self.scatter), Some(&binds[2]), Some(12)),
            (Some(&self.sort), Some(&binds[3]), Some(24)),
            (Some(&self.finish), Some(&binds[4]), None),
            (Some(&self.trace), Some(&binds[5]), Some(36)),
        ];
        for (pipeline, bind, offset) in stages {
            let Some((pipeline, bind)) = pipeline.zip(bind) else {
                continue;
            };
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("exact flora visibility execution"),
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bind, &[]);
            if let Some(offset) = offset {
                pass.dispatch_workgroups_indirect(&self.dispatch_args, offset);
            } else {
                pass.dispatch_workgroups(1, 1, 1);
            }
        }
        self.active.set(true);
    }

    pub(super) fn bytes(&self) -> u64 {
        self.table.size()
            + self.results.size()
            + self.dispatch_args.size()
            + self.fallback_args.size()
    }

    pub(super) fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        normal: (&wgpu::RenderPipeline, &wgpu::BindGroup),
    ) -> bool {
        if let Some(binds) = self.render_binds.as_ref().filter(|_| self.active.get()) {
            // Overflow candidates draw first. An earlier instance at the
            // same quantized depth can then win the exact Less-test tie.
            pass.set_pipeline(&self.fallback);
            pass.set_bind_group(0, &binds[1], &[]);
            pass.draw_indirect(&self.fallback_args, 16);
            pass.set_pipeline(&self.raster);
            pass.set_bind_group(0, &binds[0], &[]);
            pass.draw_indirect(&self.fallback_args, 32);
            pass.set_pipeline(normal.0);
            pass.set_bind_group(0, normal.1, &[]);
            pass.draw_indirect(&self.fallback_args, 0);
            return true;
        }
        false
    }
}
