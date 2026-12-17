//! A target to render into and read back, for `--dump` and tests.
//! From matrixdreams-scr's `Offscreen` (same author, MIT).

use anyhow::{Context, Result, anyhow};

use crate::Gpu;

/// The format of offscreen targets: 8-bit RGBA, not sRGB (the tone
/// curve's output is display-referred already).
pub const DUMP_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// An offscreen target and the buffer to read it back through.
#[derive(Debug)]
pub struct Offscreen {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    readback: wgpu::Buffer,
    width: u32,
    height: u32,
    bytes_per_row: u32,
}

impl Offscreen {
    /// A target of `size` pixels in [`DUMP_FORMAT`].
    pub fn new(gpu: &Gpu, size: [u32; 2]) -> Offscreen {
        let (width, height) = (size[0].max(1), size[1].max(1));
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("offscreen"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DUMP_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let bytes_per_row = (width * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: u64::from(bytes_per_row) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Offscreen {
            texture,
            view,
            readback,
            width,
            height,
            bytes_per_row,
        }
    }

    /// The target's view.
    pub fn view(&self) -> &wgpu::TextureView {
        &self.view
    }

    /// Size in pixels.
    pub fn size(&self) -> [u32; 2] {
        [self.width, self.height]
    }

    /// What the target holds, as tightly packed RGBA8 rows.
    pub fn read(&self, gpu: &Gpu) -> Result<Vec<u8>> {
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            self.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &self.readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.bytes_per_row),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width: self.width,
                height: self.height,
                depth_or_array_layers: 1,
            },
        );
        gpu.queue.submit([encoder.finish()]);

        let (tx, rx) = std::sync::mpsc::channel();
        self.readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| anyhow!("waiting for the GPU: {e}"))?;
        rx.recv()
            .context("map callback never ran")?
            .context("mapping the readback buffer")?;
        let mut rgba = Vec::with_capacity((self.width * self.height * 4) as usize);
        {
            let data = self
                .readback
                .slice(..)
                .get_mapped_range()
                .map_err(|e| anyhow!("reading the mapped buffer: {e}"))?;
            let row_bytes = (self.width * 4) as usize;
            for row in data.chunks(self.bytes_per_row as usize) {
                rgba.extend_from_slice(&row[..row_bytes]);
            }
        }
        self.readback.unmap();
        Ok(rgba)
    }

    /// Save what the target holds as a PNG.
    pub fn save_png(&self, gpu: &Gpu, path: &std::path::Path) -> Result<()> {
        let rgba = self.read(gpu)?;
        image::save_buffer(
            path,
            &rgba,
            self.width,
            self.height,
            image::ExtendedColorType::Rgba8,
        )
        .with_context(|| format!("writing {}", path.display()))
    }
}
