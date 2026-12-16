//! Fixed-clock review only. Copy the actual presented attachment, after
//! composition and UI. Never include these readbacks in a timing run.
use super::{Gpu, Result};
use std::path::Path;

pub(super) fn record(gpu: &Gpu, texture: &wgpu::Texture, folder: &Path, frame: u64) -> Result<()> {
    use wgpu::TextureFormat::*;
    let bgra = match texture.format() {
        Rgba8Unorm | Rgba8UnormSrgb => false,
        Bgra8Unorm | Bgra8UnormSrgb => true,
        _ => return Err("frame recording needs an 8-bit color surface".into()),
    };
    let size = texture.size();
    let row = (size.width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("fixed replay film"),
        size: u64::from(row) * u64::from(size.height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(size.height),
            },
        },
        size,
    );
    gpu.queue.submit(Some(encoder.finish()));
    let (tx, rx) = std::sync::mpsc::channel();
    buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    gpu.device.poll(wgpu::Maintain::Wait);
    rx.recv()??;
    let bytes = buffer.slice(..).get_mapped_range();
    let mut rgb = Vec::with_capacity((size.width * size.height * 3) as usize);
    for line in bytes.chunks_exact(row as usize) {
        for p in line[..size.width as usize * 4].chunks_exact(4) {
            if bgra {
                rgb.extend_from_slice(&[p[2], p[1], p[0]]);
            } else {
                rgb.extend_from_slice(&p[..3]);
            }
        }
    }
    let file = std::fs::File::create_new(folder.join(format!("{frame:06}.png")))?;
    let mut png = png::Encoder::new(file, size.width, size.height);
    png.set_color(png::ColorType::Rgb);
    png.set_depth(png::BitDepth::Eight);
    png.set_compression(png::Compression::Fast);
    png.write_header()?.write_image_data(&rgb)?;
    Ok(())
}
