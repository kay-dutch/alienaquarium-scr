//! The density probe: the particles counted per cell of a coarse grid on
//! the GPU (`wgsl/fluoddity/density.wgsl`) and read back without stalling
//! the frame, for the framing to find the bodies.
//!
//! [`Probe::request`] queues the count and a copy into a mapped buffer;
//! [`Probe::poll`] hands the counts over once the GPU is done, a frame or
//! two later. One request at a time.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use fluoddity_core::metrics::Density;

use crate::shaders;
use crate::simulation::{Simulation, shader};

/// Particles per workgroup (the shader's `@workgroup_size`).
const WORKGROUP: u32 = 256;

/// The mapping's state, set by its callback.
const PENDING: u8 = 0;
const MAPPED: u8 = 1;
const FAILED: u8 = 2;

/// Counts particles per cell, asynchronously.
#[derive(Debug)]
pub struct Probe {
    grid: [u32; 2],
    entities: u32,
    pipeline: wgpu::ComputePipeline,
    bind_group: wgpu::BindGroup,
    counts: wgpu::Buffer,
    staging: wgpu::Buffer,
    /// The mapping in flight, if any.
    pending: Option<Arc<AtomicU8>>,
}

impl Probe {
    /// A probe of `simulation`'s particles on a `grid` of cells over its
    /// world (valid until the simulation is rebuilt).
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        simulation: &Simulation,
        grid: [u32; 2],
    ) -> Probe {
        let half = fluoddity_core::sizing::world_half_extent(simulation.canvas_size());
        let entities = simulation.entity_count();
        let mut uniforms = [0u8; 32];
        for (i, v) in [grid[0], grid[1], entities, 0].iter().enumerate() {
            uniforms[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
        for (i, v) in [half[0] as f32, half[1] as f32].iter().enumerate() {
            uniforms[16 + i * 4..20 + i * 4].copy_from_slice(&v.to_le_bytes());
        }
        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("density uniforms"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&uniform_buffer, 0, &uniforms);
        let size = u64::from(grid[0]) * u64::from(grid[1]) * 4;
        let counts = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("density counts"),
            size,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("density readback"),
            size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("density"),
            entries: &[
                entry(0, wgpu::BufferBindingType::Uniform),
                entry(1, wgpu::BufferBindingType::Storage { read_only: true }),
                entry(2, wgpu::BufferBindingType::Storage { read_only: false }),
            ],
        });
        let module = shader(device, "density", shaders::DENSITY);
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("density"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("density"),
                    bind_group_layouts: &[Some(&layout)],
                    immediate_size: 0,
                }),
            ),
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("density"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: simulation.entities().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: counts.as_entire_binding(),
                },
            ],
        });
        Probe {
            grid,
            entities,
            pipeline,
            bind_group,
            counts,
            staging,
            pending: None,
        }
    }

    /// The grid, cells across and down.
    pub fn grid(&self) -> [u32; 2] {
        self.grid
    }

    /// Whether a count is in flight.
    pub fn is_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// Count the particles as they are now (after what is already
    /// queued), unless a count is in flight.
    pub fn request(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        if self.pending.is_some() {
            return;
        }
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("density"),
        });
        encoder.clear_buffer(&self.counts, 0, None);
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("density"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.dispatch_workgroups(self.entities.div_ceil(WORKGROUP), 1, 1);
        }
        encoder.copy_buffer_to_buffer(&self.counts, 0, &self.staging, 0, self.counts.size());
        queue.submit([encoder.finish()]);
        let state = Arc::new(AtomicU8::new(PENDING));
        let flag = Arc::clone(&state);
        self.staging
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |r| {
                flag.store(if r.is_ok() { MAPPED } else { FAILED }, Ordering::Release);
            });
        self.pending = Some(state);
    }

    /// The counts, once the GPU has them (`wait`: block until then), as a
    /// [`Density`] without per-particle cells; none while still counting or
    /// with nothing requested.
    pub fn poll(&mut self, device: &wgpu::Device, wait: bool) -> anyhow::Result<Option<Density>> {
        let Some(state) = &self.pending else {
            return Ok(None);
        };
        let poll = if wait {
            wgpu::PollType::wait_indefinitely()
        } else {
            wgpu::PollType::Poll
        };
        device
            .poll(poll)
            .map_err(|e| anyhow::anyhow!("polling the GPU: {e}"))?;
        match state.load(Ordering::Acquire) {
            PENDING => Ok(None),
            FAILED => {
                self.pending = None;
                Err(anyhow::anyhow!("mapping the density counts failed"))
            }
            _ => {
                let count = {
                    let data = self
                        .staging
                        .slice(..)
                        .get_mapped_range()
                        .map_err(|e| anyhow::anyhow!("reading the density counts: {e}"))?;
                    data.as_chunks::<4>()
                        .0
                        .iter()
                        .map(|c| u32::from_le_bytes(*c))
                        .collect()
                };
                self.staging.unmap();
                self.pending = None;
                Ok(Some(Density {
                    width: self.grid[0] as usize,
                    height: self.grid[1] as usize,
                    count,
                    cell_of: Vec::new(),
                }))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Gpu;

    /// The GPU's counts are the CPU reference's (`metrics::density`) for
    /// a world a few seconds in. Skipped without a GPU.
    #[test]
    fn counts_match_the_reference() {
        let Ok(gpu) = Gpu::headless() else {
            eprintln!("no GPU: skipped");
            return;
        };
        let preset = fluoddity_core::preset::find("Orchids").unwrap();
        let desk = fluoddity_core::desk::Desk::new(
            vec![fluoddity_core::desk::Rect::new(0.0, 0.0, 480.0, 270.0)],
            1.0,
        );
        let mut simulation = Simulation::new(
            &gpu.device,
            &gpu.queue,
            &preset.saved.configs[0],
            preset.saved.world,
            desk.canvas,
            desk.entities,
        );
        for _ in 0..30 {
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            simulation.run_frame(&mut encoder, 4, |_| false, |_, _, _| {});
            gpu.queue.submit([encoder.finish()]);
        }
        let grid = [desk.canvas[0] / 4, desk.canvas[1] / 4];
        let mut probe = Probe::new(&gpu.device, &gpu.queue, &simulation, grid);
        probe.request(&gpu.device, &gpu.queue);
        let gpu_counts = probe.poll(&gpu.device, true).unwrap().unwrap();
        let positions = simulation.read_positions().unwrap();
        let half = fluoddity_core::sizing::world_half_extent(desk.canvas).map(|h| h as f32);
        let cpu =
            fluoddity_core::metrics::density(&positions, half, grid[0] as usize, grid[1] as usize);
        assert_eq!(gpu_counts.count.iter().sum::<u32>(), desk.entities);
        // Float rounding at a cell edge may put a particle next door.
        let differing = gpu_counts
            .count
            .iter()
            .zip(&cpu.count)
            .filter(|(a, b)| a != b)
            .count();
        assert!(
            differing * 1000 <= cpu.count.len(),
            "{differing} of {} cells differ",
            cpu.count.len()
        );
        assert!(!probe.is_pending());
        assert!(probe.poll(&gpu.device, false).unwrap().is_none());
    }
}
