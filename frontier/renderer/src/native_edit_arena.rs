//! Stages exact edited-column rows in device memory. Ordinary edits write
//! only their affected patches and hierarchy ancestors.
use super::{roof_offset, unpack_height, OverlayPatch, Window, WindowOverlay, SIDE};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    sync::Arc,
};

const ROW_BYTES: usize = std::mem::size_of::<[i32; 4]>();
const SPARE_HEADERS: usize = 64;
const SPARE_BODY_ROWS: usize = 65_536;

#[derive(Clone)]
pub(super) struct EditArena {
    header_rows: usize,
    slots: BTreeMap<i32, Range<usize>>,
    available: Vec<Range<usize>>,
    roof_changes: BTreeMap<usize, i32>,
}

impl Window {
    fn overlay_roof_changes(&self, overlay: &WindowOverlay) -> BTreeMap<usize, i32> {
        let mut changed = BTreeMap::new();
        for (&index, patch) in &overlay.patches {
            let [mut x, mut z] = [index as usize % SIDE, index as usize / SIDE];
            changed.insert(roof_offset(SIDE) + index as usize, patch.roof);
            let height = unpack_height(patch.roof);
            let mut side = SIDE / 2;
            while side > 0 {
                x /= 2;
                z /= 2;
                let index = roof_offset(side) + z * side + x;
                let roof = changed.entry(index).or_insert(self.roofs[index]);
                *roof = (*roof).max(height);
                side /= 2;
            }
        }
        changed
    }
}

fn copy_patch_rows(patch: &OverlayPatch, start: usize, target: &mut [[i32; 4]]) {
    target.copy_from_slice(&patch.rows);
    for header in &mut target[..patch.columns] {
        header[1] += start as i32;
    }
}

fn directory(overlay: &WindowOverlay, slots: &BTreeMap<i32, Range<usize>>) -> Vec<[i32; 4]> {
    let mut rows = Vec::with_capacity(overlay.patches.len() + 1);
    rows.push([overlay.patches.len() as i32, 0, 0, 0]);
    for (&index, patch) in &overlay.patches {
        let start = slots[&index].start;
        let lookup = if patch.dense_index == 0 { 0 } else { start + patch.dense_index };
        rows.push([index, start as i32, patch.columns as i32, lookup as i32]);
    }
    rows
}

fn can_stage(device: &wgpu::Device, rows: usize) -> bool {
    let bytes = rows as u64 * ROW_BYTES as u64;
    let limits = device.limits();
    bytes <= limits.max_buffer_size && bytes <= u64::from(limits.max_storage_buffer_binding_size)
}

pub(super) fn upload(
    window: &Window,
    device: &wgpu::Device,
    overlay: &WindowOverlay,
) -> (wgpu::Buffer, wgpu::Buffer, usize, Option<EditArena>) {
    let header_count = overlay.patches.len() + 1;
    let used = header_count + overlay.patches.values().map(|p| p.rows.len()).sum::<usize>();
    let reserve = can_stage(device, used + SPARE_HEADERS + SPARE_BODY_ROWS);
    let header_rows = header_count + if reserve { SPARE_HEADERS } else { 0 };
    let rows = used
        + if reserve {
            SPARE_HEADERS + SPARE_BODY_ROWS
        } else {
            0
        };
    let mut slots = BTreeMap::new();
    let mut end = header_rows;
    for (&key, patch) in &overlay.patches {
        let after = end + patch.rows.len();
        slots.insert(key, end..after);
        end = after;
    }
    let mut usage = wgpu::BufferUsages::STORAGE;
    if reserve {
        usage |= wgpu::BufferUsages::COPY_DST;
    }
    if cfg!(test) {
        usage |= wgpu::BufferUsages::COPY_SRC;
    }
    let edits = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("native sparse column edit rows"),
        size: (rows * ROW_BYTES) as u64,
        usage,
        mapped_at_creation: true,
    });
    {
        let mut view = edits.slice(..).get_mapped_range_mut();
        let output: &mut [[i32; 4]] = bytemuck::cast_slice_mut(&mut view);
        output[..header_count].copy_from_slice(&directory(overlay, &slots));
        for (&key, patch) in &overlay.patches {
            let at = &slots[&key];
            copy_patch_rows(patch, at.start, &mut output[at.clone()]);
        }
    }
    edits.unmap();

    let roof_changes = window.overlay_roof_changes(overlay);
    let roofs = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("native terrain roofs with sparse modifications"),
        size: (window.roofs.len() * std::mem::size_of::<i32>()) as u64,
        usage,
        mapped_at_creation: true,
    });
    {
        let mut view = roofs.slice(..).get_mapped_range_mut();
        let output: &mut [i32] = bytemuck::cast_slice_mut(&mut view);
        output.copy_from_slice(&window.roofs);
        for (&index, &height) in &roof_changes {
            output[index] = height;
        }
    }
    roofs.unmap();
    let arena = reserve.then_some(EditArena {
        header_rows,
        slots,
        available: vec![end..rows],
        roof_changes,
    });
    (roofs, edits, overlay.patches.len(), arena)
}

impl EditArena {
    fn coalesce_free(&mut self) {
        let mut merged: Vec<Range<usize>> = Vec::with_capacity(self.available.len());
        self.available.sort_unstable_by_key(|range| range.start);
        for range in self.available.drain(..) {
            if let Some(last) = merged.last_mut().filter(|last| last.end == range.start) {
                last.end = range.end;
            } else {
                merged.push(range);
            }
        }
        self.available = merged;
    }

    fn reserve(&mut self, len: usize) -> Option<Range<usize>> {
        let index = self.available.iter().position(|span| span.len() >= len)?;
        let span = &mut self.available[index];
        let start = span.start;
        span.start += len;
        if span.is_empty() {
            self.available.remove(index);
        }
        Some(start..start + len)
    }

    pub(super) fn update(
        &self,
        window: &Window,
        queue: &wgpu::Queue,
        [_, roof_buffer, edit_buffer]: &[wgpu::Buffer; 3],
        previous: &WindowOverlay,
        next: &WindowOverlay,
    ) -> Option<Self> {
        if previous.origin != next.origin || previous.support != next.support || next.patches.len() >= self.header_rows {
            return None;
        }
        let keys: BTreeSet<_> = previous
            .patches
            .keys()
            .chain(next.patches.keys())
            .copied()
            .collect();
        let changed: Vec<_> = keys
            .into_iter()
            .filter(
                |key| match (previous.patches.get(key), next.patches.get(key)) {
                    (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
                    _ => true,
                },
            )
            .collect();
        let mut layout = self.clone();
        for key in &changed {
            if let Some(span) = layout.slots.remove(key) {
                layout.available.push(span);
            }
        }
        layout.coalesce_free();
        for &key in &changed {
            if let Some(patch) = next.patches.get(&key) {
                let span = layout.reserve(patch.rows.len())?;
                layout.slots.insert(key, span);
            }
        }
        let roof_changes = window.overlay_roof_changes(next);
        let roof_keys: BTreeSet<_> = layout
            .roof_changes
            .keys()
            .chain(roof_changes.keys())
            .copied()
            .collect();
        let roofs: Vec<_> = roof_keys
            .into_iter()
            .filter_map(|index| {
                let base = window.roofs[index];
                let previous = layout.roof_changes.get(&index).copied().unwrap_or(base);
                let current = roof_changes.get(&index).copied().unwrap_or(base);
                (previous != current).then_some((index, current))
            })
            .collect();
        // Large edit batches can rebuild in one staging operation. Plan all
        // offsets and writes before mutating any buffer used by the renderer.
        if roofs.len() > 128 || changed.len() > SPARE_HEADERS {
            return None;
        }
        for &key in &changed {
            if let Some(patch) = next.patches.get(&key) {
                let span = &layout.slots[&key];
                let mut rows = vec![[0; 4]; patch.rows.len()];
                copy_patch_rows(patch, span.start, &mut rows);
                queue.write_buffer(
                    edit_buffer,
                    (span.start * ROW_BYTES) as u64,
                    bytemuck::cast_slice(&rows),
                );
            }
        }
        if !changed.is_empty() {
            let header = directory(next, &layout.slots);
            queue.write_buffer(edit_buffer, 0, bytemuck::cast_slice(&header));
        }
        for (index, value) in roofs {
            queue.write_buffer(roof_buffer, (index * 4) as u64, bytemuck::bytes_of(&value));
        }
        layout.roof_changes = roof_changes;
        Some(layout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{mesh, Gpu};
    use frontier_world::{Cell, FbmParams, FbmRecipe, FbmTerrain, Material, World};

    fn read<T: bytemuck::Pod>(gpu: &Gpu, buffer: &wgpu::Buffer) -> Vec<T> {
        let staging = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("native edit arena verification"),
            size: buffer.size(),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(buffer, 0, &staging, 0, buffer.size());
        gpu.queue.submit(Some(encoder.finish()));
        let (tx, rx) = std::sync::mpsc::channel();
        staging
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |mapped| tx.send(mapped).unwrap());
        gpu.device.poll(wgpu::Maintain::Wait);
        rx.recv().unwrap().unwrap();
        let data = staging.slice(..).get_mapped_range();
        bytemuck::cast_slice(&data).to_vec()
    }

    fn assert_gpu_overlay(
        gpu: &Gpu,
        window: &Window,
        overlay: &WindowOverlay,
        buffers: &[wgpu::Buffer; 3],
    ) {
        let entries = read::<[i32; 4]>(gpu, &buffers[2]);
        assert_eq!(entries[0][0], overlay.patches.len() as i32);
        for ((&key, patch), header) in overlay.patches.iter().zip(&entries[1..]) {
            let [index, start, columns, _] = *header;
            assert_eq!(key, index);
            assert_eq!(columns as usize, patch.columns);
            let count = patch.rows.len();
            let start = start as usize;
            let actual = &entries[start..start + count];
            let mut expected = vec![[0; 4]; count];
            copy_patch_rows(patch, start, &mut expected);
            assert!(actual == expected, "different native rows in patch {key}");
        }
        let mut expected = window.roofs.clone();
        for (index, height) in window.overlay_roof_changes(overlay) {
            expected[index] = height;
        }
        assert!(
            read::<i32>(gpu, &buffers[1]) == expected,
            "different roof words"
        );
    }

    #[test]
    #[ignore = "requires a hardware Vulkan GPU to render edits and their reversions"]
    fn edit_replaces_and_releases_the_visible_first_hit() {
        use crate::{settings::VisualSettings, Camera};
        use glam::DVec3;

        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..Default::default()
        });
        let empty = mesh::Mesh {
            vertices: Vec::new(),
            indices: Vec::new(),
            origin: Cell::default(),
            exposed_native_faces: 0,
        };
        let mut gpu = pollster::block_on(Gpu::new(
            &instance,
            None,
            Some(wgpu::TextureFormat::Rgba32Float),
            &empty,
            1,
            false,
            false,
        ))
        .unwrap();
        let terrain = FbmTerrain::new(
            19,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )
        .unwrap()
        .with_native_detail();
        let initial = World::from_fbm_terrain(terrain).with_vegetation().with_module_flora(true);
        let mut world = initial.clone();
        let mut camera = Camera { exact: None,
            position: DVec3::new(-4680., 2000., -16325.),
            yaw: 0.,
            pitch: -0.25,
            roll: 0.,
            // Isolate the sparse owner. At a 6 km far plane two unrelated
            // distant trees can share a Depth32Float value and exchange
            // their original draw order between otherwise identical frames.
            far: 128.,
            fov_y: 60.,
        };
        let settings = VisualSettings {
            view_distance: camera.far,
            native_lattice: true,
            native_detail: true,
            vegetation: true,
            module_flora: true,
            capture_terrain_distance: true,
            msaa: 1,
            naadf_enabled: false,
            ..Default::default()
        };
        let placed = Cell::from_meters((camera.position + DVec3::new(12., -2.1, 4.)).to_array());
        camera.set_explicit_pose(Some(camera.position.to_array()), Some(placed.center_m()));
        gpu.configure_visuals(&world, &settings);
        gpu.init_rolling(&world, camera).unwrap();
        let path =
            std::env::temp_dir().join(format!("frontier-edited-arena-{}.png", std::process::id()));
        let raw = path.with_extension("linear_rgb.f32");
        let mut before = None;
        for stage in 0..9 {
            match stage {
                1 => world.set(placed, Material::Stone),
                2 => world.set(placed, Material::Wood),
                3 => world.set(placed, Material::Water),
                4 | 8 => world = initial.clone(),
                5 => world.set_fluid_occupancy([(placed, true)]),
                // Publish a different patch into the same resident buffers
                // while the visible fluid and its foliage mask stay intact.
                6 => world.set_fluid_occupancy([(Cell { x: placed.x - 256, ..placed }, true)]),
                7 => world.set_fluid_occupancy([(placed, false)]),
                _ => {}
            }
            let begun = std::time::Instant::now();
            gpu.update_rolling(&world, camera).unwrap();
            eprintln!(
                "visible edit step {stage}: {:.3} ms CPU update",
                begun.elapsed().as_secs_f64() * 1000.
            );
            gpu.capture(&world, &camera, &path, 65, 37).unwrap();
            let words = std::fs::read(&raw).unwrap();
            let index = (18 * 65 + 32) * 12;
            let actual = f32::from_le_bytes(words[index..index + 4].try_into().unwrap());
            if stage == 0 {
                before = Some(words);
            } else if matches!(stage, 4 | 7 | 8) {
                let reference = before.as_ref().unwrap();
                let mismatches = reference.chunks_exact(12).zip(words.chunks_exact(12))
                    .enumerate().filter(|(_, (a,b))| a != b)
                    .map(|(i,(a,b))| (i%65,i/65,
                        f32::from_le_bytes(a[..4].try_into().unwrap()),
                        f32::from_le_bytes(b[..4].try_into().unwrap()))).collect::<Vec<_>>();
                assert!(mismatches.is_empty(), "stage {stage}: {} differing native distances, first {:?}",
                    mismatches.len(), &mismatches[..mismatches.len().min(8)]);
            } else {
                let hit = frontier_world::raycast(
                    &world,
                    camera.position.to_array(),
                    camera.direction().as_dvec3().to_array(),
                    f64::from(camera.far),
                )
                .unwrap();
                assert_eq!(hit.cell, placed);
                assert!((f64::from(actual) - hit.distance).abs() < 0.025);
            }
        }
        for output in [path.clone(), raw, path.with_extension("capture.json"), path.with_extension("coverage.f32"), path.with_extension("depth.f32")] {
            let _ = std::fs::remove_file(output);
        }
    }

    #[test]
    #[ignore = "requires a hardware Vulkan GPU to read back sparse edits and roof bounds"]
    fn edited_arena_roundtrip_preserves_gpu_data() {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..Default::default()
        });
        let empty = mesh::Mesh {
            vertices: Vec::new(),
            indices: Vec::new(),
            origin: Cell::default(),
            exposed_native_faces: 0,
        };
        let gpu = pollster::block_on(Gpu::new(
            &instance,
            None,
            Some(wgpu::TextureFormat::Rgba32Float),
            &empty,
            1,
            false,
            false,
        ))
        .unwrap();
        let terrain = FbmTerrain::new(
            19,
            FbmParams {
                recipe: FbmRecipe::Eroded,
                ..Default::default()
            },
        )
        .unwrap()
        .with_native_detail();
        let original = World::from_fbm_terrain(terrain.clone());
        let origin = [-212992, -393216];
        let window = Window::sample(&terrain, origin, None, false, false, true, 0..SIDE);
        let mut overlay = window.build_overlay(&original, None);
        let (roofs, edits, _, layout) = upload(&window, &gpu.device, &overlay);
        let mut layout = layout.unwrap();
        let buffers = [window.upload_controls(&gpu.device), roofs, edits];
        assert_gpu_overlay(&gpu, &window, &overlay, &buffers);

        let mut edited = original.clone();
        let a = Cell {
            x: origin[0] + 155,
            y: 24000,
            z: origin[1] + 20,
        };
        let b = Cell {
            x: origin[0] + 674,
            y: 17000,
            z: origin[1] + 470,
        };
        for stage in 0..4 {
            match stage {
                0 => edited.set_batch([(a, Material::Stone), (b, Material::Wood)]),
                1 => edited.set(a, Material::Water),
                2 => edited.set(Cell { y: a.y + 1, ..a }, Material::Flower),
                _ => edited = original.clone(),
            }
            let begun = std::time::Instant::now();
            let next = window.build_overlay(&edited, Some(&overlay));
            layout = layout
                .update(&window, &gpu.queue, &buffers, &overlay, &next)
                .unwrap();
            eprintln!(
                "edit step {stage}: {:.3} ms CPU preparation and enqueue",
                begun.elapsed().as_secs_f64() * 1000.
            );
            let rebuilt = window.build_overlay(&edited, None);
            assert!(next.patches == rebuilt.patches);
            assert_gpu_overlay(&gpu, &window, &next, &buffers);
            overlay = next;
        }
    }
}
