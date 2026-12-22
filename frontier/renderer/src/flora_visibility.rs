//! Screen tile visibility for overlapping opaque native plant bounds.
use super::{buffer, AircraftShadow};
use std::cell::Cell;

const REF_CAPACITY: u64 = 4096 * 256;

const RESULT_BYTES: u64 = 12 * crate::native_lattice::MAX_COMPUTE_PIXELS as u64;

pub(super) struct FloraVisibility {
    dispatch: wgpu::ComputePipeline,
    estimate: Option<wgpu::ComputePipeline>,
    choose: wgpu::ComputePipeline,
    scatter: wgpu::ComputePipeline,
    pool: Option<[wgpu::ComputePipeline; 2]>,
    pool_binds: Option<[wgpu::BindGroup; 2]>,
    sort: wgpu::ComputePipeline,
    finish: wgpu::ComputePipeline,
    trace: wgpu::ComputePipeline,
    raster: wgpu::RenderPipeline,
    fallback: wgpu::RenderPipeline,
    table: wgpu::Buffer,
    band_start: Option<u64>,
    tile: u32,
    max_tiles: u32,
    header: u64,
    profile_work: bool,
    work_buffer: wgpu::Buffer,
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
        let depth_bands =
            crate::woodland_volume::render_option("FRONTIER_FLORA_DEPTH_BANDS", false);
        let pooled =
            depth_bands || crate::woodland_volume::render_option("FRONTIER_FLORA_POOLED", true);
        let tile = if pooled {
            std::env::var("FRONTIER_FLORA_TILE_EDGE")
                .ok()
                .and_then(|s| s.parse().ok())
                .filter(|n| matches!(n, 8 | 16 | 32))
                .unwrap_or(16)
        } else {
            32
        };
        let max_tiles = match tile {
            8 => 32768,
            16 => 16384,
            _ => 4096,
        };
        let header = 4 * u64::from(max_tiles) + 2116;
        let table_bytes = 4 * (header + REF_CAPACITY);
        let reference_limit = std::env::var("FRONTIER_FLORA_REF_LIMIT")
            .ok()
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(REF_CAPACITY as u32)
            .clamp(1, REF_CAPACITY as u32);
        let tile_constant = std::collections::HashMap::from([
            ("FLORA_BIN_EDGE".to_owned(), f64::from(tile)),
            ("FLORA_POOL_LIMIT".to_owned(), f64::from(reference_limit)),
        ]);
        let empty = std::collections::HashMap::new();
        let compute = |name, constants: &std::collections::HashMap<String, f64>| {
            let mut constants = constants.clone();
            constants.extend(tile_constant.clone());
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(name),
                layout: None,
                module: shader,
                entry_point: Some(name),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &constants,
                    ..Default::default()
                },
                cache: None,
            })
        };
        let mut graphics_constants = constants.clone();
        graphics_constants.extend(tile_constant.clone());
        graphics_constants.insert("FLORA_POOLED".to_owned(), f64::from(pooled));
        let graphics = |vertex, entry| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: None,
                vertex: wgpu::VertexState {
                    module: shader,
                    entry_point: Some(vertex),
                    buffers: &[],
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants: &tile_constant,
                        ..Default::default()
                    },
                },
                fragment: Some(wgpu::FragmentState {
                    module: shader,
                    entry_point: Some(entry),
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants: &graphics_constants,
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
        let gate = if pooled { 0 } else { gate };
        let selection =
            std::collections::HashMap::from([("FLORA_OVERDRAW_GATE".to_owned(), f64::from(gate))]);
        let masks = tile == 32
            && !depth_bands
            && depth_tiles_available
            && std::env::var_os("FRONTIER_FLORA_BIN_MASKS").is_some_and(|v| v == "1");
        let fallback_bits =
            crate::woodland_volume::render_option("FRONTIER_FLORA_FALLBACK_BITS", false);
        let mut spill = std::collections::HashMap::from([(
            "FLORA_SPILL_LOCAL".to_owned(),
            f64::from(std::env::var_os("FRONTIER_FLORA_SPILL_LOCAL").is_some_and(|v| v == "1")),
        )]);
        let pooled_constants =
            std::collections::HashMap::from([("FLORA_POOLED".to_owned(), f64::from(pooled))]);
        spill.extend(pooled_constants.clone());
        spill.insert("FLORA_DEPTH_BANDS".to_owned(), f64::from(depth_bands));
        let band_constants = std::collections::HashMap::from([
            ("FLORA_DEPTH_BANDS".to_owned(), f64::from(depth_bands)),
            (
                "FLORA_PROFILE_BINS".to_owned(),
                f64::from(std::env::var_os("FRONTIER_FLORA_BIN_PROFILE").is_some()),
            ),
        ]);
        spill.insert("FLORA_FALLBACK_BITS".to_owned(), f64::from(fallback_bits));
        let mut mask_constants =
            std::collections::HashMap::from([("FLORA_BIN_MASKS".to_owned(), f64::from(masks))]);
        mask_constants.extend(spill.clone());
        mask_constants.insert(
            "FLORA_PROFILE_BINS".to_owned(),
            f64::from(std::env::var_os("FRONTIER_FLORA_BIN_PROFILE").is_some()),
        );
        mask_constants.insert(
            "FLORA_TILE_ENTRY".to_owned(),
            f64::from(
                !depth_bands
                    && crate::woodland_volume::render_option("FRONTIER_FLORA_TILE_ENTRY", false),
            ),
        );
        // The compact sorted references have spare high bits only when
        // tile-entry distance keys are off. Banded bins bypass sorting.
        let tile_slabs = pooled && !depth_bands && !masks
            && mask_constants["FLORA_TILE_ENTRY"] == 0.
            && crate::woodland_volume::render_option("FRONTIER_FLORA_TILE_SLABS", true);
        mask_constants.insert("FLORA_TILE_SLABS".to_owned(), f64::from(tile_slabs));
        let profile_work =
            crate::woodland_volume::render_option("FRONTIER_FLORA_TRACE_PROFILE", false);
        let mut trace_constants = constants.clone();
        trace_constants.insert(
            "FLORA_HIT_BOUND".to_owned(),
            f64::from(crate::woodland_volume::render_option("FRONTIER_FLORA_HIT_BOUND", false)),
        );
        trace_constants.insert(
            "FLORA_STABLE_HITS".to_owned(),
            f64::from(
                pooled && crate::woodland_volume::render_option("FRONTIER_FLORA_STABLE_HITS", true),
            ),
        );
        trace_constants.insert("FLORA_PROFILE_WORK".to_owned(), f64::from(profile_work));
        trace_constants.extend(mask_constants.clone());
        trace_constants.insert(
            "FLORA_CLOSEST_CLIP".to_owned(),
            f64::from(std::env::var_os("FRONTIER_FLORA_CLOSEST_CLIP").is_some_and(|v| v == "1")),
        );
        Self {
            dispatch: compute("flora_bin_dispatch", &empty),
            estimate: (gate > 0).then(|| compute("flora_estimate", &selection)),
            choose: compute("flora_bin_choose", &selection),
            scatter: compute("flora_bin_scatter", &spill),
            pool: pooled.then(|| {
                [
                    compute("flora_pool_count", &band_constants),
                    compute("flora_pool_reserve", &band_constants),
                ]
            }),
            pool_binds: None,
            sort: compute("flora_bin_sort", &mask_constants),
            finish: compute("flora_bin_fallback_args", &pooled_constants),
            trace: compute("flora_bin_trace", &trace_constants),
            raster: graphics("rolling_triangle", "flora_scene_tile_result"),
            fallback: graphics(
                if fallback_bits {
                    "flora_fallback_vertex"
                } else {
                    "flora_vertex"
                },
                "flora_scene_tile_fallback",
            ),
            profile_work,
            work_buffer: storage(
                "sampled vegetation ray operations",
                32,
                wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            ),
            band_start: depth_bands.then_some(table_bytes),
            tile,
            max_tiles,
            header,
            table: storage(
                "exact plant screen bins",
                table_bytes
                    + if depth_bands {
                        48 * 4 * u64::from(max_tiles)
                    } else if masks {
                        4 * REF_CAPACITY
                    } else {
                        0
                    },
                wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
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
        self.pool_binds = self.pool.as_ref().map(|pipelines| {
            [
                compute(
                    &pipelines[0],
                    &[
                        buffer(0, view),
                        buffer(43, instances),
                        buffer(44, draw),
                        buffer(64, &self.table),
                    ],
                ),
                compute(&pipelines[1], &[buffer(0, view), buffer(64, &self.table)]),
            ]
        });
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
                    buffer(32, lattice),
                    buffer(41, atlas),
                    buffer(43, instances),
                    buffer(45, edits),
                    buffer(53, depth_tiles),
                    buffer(64, &self.table),
                ],
            ),
            compute(
                &self.finish,
                &[
                    buffer(44, draw),
                    buffer(64, &self.table),
                    buffer(68, &self.dispatch_args),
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
                    buffer(44, draw),
                    buffer(45, edits),
                    buffer(65, &self.table),
                    buffer(66, &self.results),
                    buffer(70, &self.work_buffer),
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
                    // Color can query local canopy visibility. The shader
                    // layout retains these bindings even with the flag off.
                    buffer(41, atlas),
                    buffer(43, instances),
                    buffer(45, edits),
                    buffer(65, &self.table),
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
        let [bins_x, bins_y] = size.map(|x| x.div_ceil(self.tile));
        self.active.set(false);
        if size[0].saturating_mul(size[1]) > crate::native_lattice::MAX_COMPUTE_PIXELS
            || bins_x.saturating_mul(bins_y) > self.max_tiles
        {
            return;
        }
        let Some(binds) = &self.compute_binds else {
            return;
        };
        encoder.clear_buffer(&self.table, 0, Some(self.header * 4));
        if let Some(start) = self.band_start {
            encoder.clear_buffer(
                &self.table,
                start,
                Some(u64::from(bins_x * bins_y) * 48 * 4),
            );
        }
        if self.profile_work {
            encoder.clear_buffer(&self.work_buffer, 0, None);
        }
        let pool = self.pool.as_ref().zip(self.pool_binds.as_ref());
        let stages = [
            (Some(&self.dispatch), Some(&binds[0]), None),
            (self.estimate.as_ref(), self.estimate_bind.as_ref(), Some(0)),
            (Some(&self.choose), Some(&binds[1]), None),
            (pool.map(|(p, _)| &p[0]), pool.map(|(_, b)| &b[0]), Some(12)),
            (pool.map(|(p, _)| &p[1]), pool.map(|(_, b)| &b[1]), Some(24)),
            (Some(&self.scatter), Some(&binds[2]), Some(12)),
            (
                self.band_start.is_none().then_some(&self.sort),
                Some(&binds[3]),
                Some(24),
            ),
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

    /// One optional readback at the end of a benchmark, outside all frame timings.
    pub(super) fn report_bins(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Option<String> {
        if !self.active.get() || std::env::var_os("FRONTIER_FLORA_BIN_PROFILE").is_none() {
            return None;
        }
        let bytes = self.header * 4;
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("last frame plant bin counters"),
            size: bytes + 32,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&self.table, 0, &staging, 0, bytes);
        if self.profile_work {
            encoder.copy_buffer_to_buffer(&self.work_buffer, 0, &staging, bytes, 32);
        }
        queue.submit(Some(encoder.finish()));
        let (tx, rx) = std::sync::mpsc::channel();
        staging
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = tx.send(result);
            });
        device.poll(wgpu::Maintain::Wait);
        rx.recv().ok()?.ok()?;
        let mapped = staging.slice(..).get_mapped_range();
        let words: &[u32] = bytemuck::cast_slice(&mapped);
        let cap = self.max_tiles as usize;
        let bins = &words[..cap];
        let overflow = bins.iter().filter(|b| **b >> 31 != 0).count();
        let nonempty = bins.iter().filter(|b| **b != 0).count();
        Some(format!(
            r#""plant_bins_last_frame":{{"tiled":{},"large_projections":{},"nonempty":{},"overflow":{},"fallback_draw":{},"marked_instances":{},"extra_bin_refs":{},"max_small":{},"pooled_refs":{},"active_tiles":{},"trace_sample":{:?}}}"#,
            words[cap + 37] != 0,
            words[cap],
            nonempty,
            overflow,
            words[cap + 35] != 0,
            words[cap + 38],
            words[cap + 39],
            words[cap + 40],
            words[cap + 41],
            words[cap + 42],
            &words[self.header as usize..self.header as usize + 7]
        ))
    }

    pub(super) fn bytes(&self) -> u64 {
        self.table.size()
            + self.work_buffer.size()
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
