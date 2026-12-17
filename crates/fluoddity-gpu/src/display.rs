//! Drawing a simulation into a target: Fluoddity-Web's `camera/camera.ts`
//! (particle sprites or the trail field, into a linear HDR target; motion
//! blur by accumulating several renders) and `assembler/` (bloom, then
//! brightness and the asinh tone curve on the way to the target).
//!
//! Per frame: [`Display::begin_frame`], [`Display::clear_accumulator`],
//! then [`Display::render`] after each sub-step the blur schedule samples,
//! then [`Display::present`].

use fluoddity_core::config::SimulationConfig;
use fluoddity_core::display::{self as d, BLOOM_LEVELS, Look, View};

use crate::Simulation;
use crate::shaders;
use crate::simulation::{sampler, shader, texture};

/// The linear HDR targets' format (`HDR_FORMAT`).
pub const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// What a view draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// One sprite per particle, coloured by its rule (upstream's default).
    Particles,
    /// The trail field, coloured by its direction (for checking physics).
    Trail,
}

/// A texture and its view.
#[derive(Debug)]
struct Target {
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
}

/// A render target of `size` in `format`.
fn target(
    device: &wgpu::Device,
    label: &str,
    size: [u32; 2],
    format: wgpu::TextureFormat,
) -> Target {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    Target {
        _texture: texture,
        view,
    }
}

/// A uniform buffer of `size` bytes.
fn uniforms(device: &wgpu::Device, label: &str, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// A uniform buffer binding (`dynamic`: at a dynamic offset, `size` bytes).
fn uniform_entry(
    binding: u32,
    visibility: wgpu::ShaderStages,
    dynamic: Option<usize>,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: dynamic.is_some(),
            min_binding_size: dynamic.and_then(|s| wgpu::BufferSize::new(s as u64)),
        },
        count: None,
    }
}

/// Additive blending (`one`, `one`).
const ADD: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
};

/// A render pipeline over a 4-vertex strip.
fn pipeline(
    device: &wgpu::Device,
    label: &str,
    layouts: &[&wgpu::BindGroupLayout],
    module: &wgpu::ShaderModule,
    vertex: &str,
    format: wgpu::TextureFormat,
    blend: Option<wgpu::BlendState>,
) -> wgpu::RenderPipeline {
    let layouts: Vec<_> = layouts.iter().map(|l| Some(*l)).collect();
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(
            &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &layouts,
                immediate_size: 0,
            }),
        ),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some(vertex),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// One render pass into `view` drawing `vertices` × `instances` with
/// `groups` (each with its dynamic offsets).
fn draw(
    encoder: &mut wgpu::CommandEncoder,
    label: &str,
    view: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
    pipeline: &wgpu::RenderPipeline,
    groups: &[(&wgpu::BindGroup, &[u32])],
    instances: u32,
) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load,
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(pipeline);
    for (i, (group, offsets)) in groups.iter().enumerate() {
        pass.set_bind_group(i as u32, *group, offsets);
    }
    pass.draw(0..4, 0..instances);
}

/// Opaque black, which every fresh render starts from.
const BLACK: wgpu::LoadOp<wgpu::Color> = wgpu::LoadOp::Clear(wgpu::Color::BLACK);

/// The display of one target.
#[derive(Debug)]
pub struct Display {
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// What it draws.
    pub mode: Mode,
    size: [u32; 2],
    hdr: Target,
    accum: Target,
    sampler: wgpu::Sampler,
    /// Renders taken this frame.
    samples_taken: u32,
    /// One render per frame: it goes straight to `hdr`, no accumulator.
    direct: bool,

    particle_pipeline: wgpu::RenderPipeline,
    particle_layout: wgpu::BindGroupLayout,
    brush_uniforms: wgpu::Buffer,
    trail_pipeline: wgpu::RenderPipeline,
    trail_texture_layout: wgpu::BindGroupLayout,
    trail_uniform_group: wgpu::BindGroup,
    view_uniforms: wgpu::Buffer,
    accum_pipeline: wgpu::RenderPipeline,
    accum_group: wgpu::BindGroup,
    accum_uniforms: wgpu::Buffer,

    bloom_down_pipeline: wgpu::RenderPipeline,
    bloom_up_pipeline: wgpu::RenderPipeline,
    bloom_layout: wgpu::BindGroupLayout,
    bloom_mips: Vec<(Target, [u32; 2])>,
    bloom_down_uniforms: wgpu::Buffer,
    bloom_up_uniforms: wgpu::Buffer,
    bloom_stride: u64,

    assembly_pipeline: wgpu::RenderPipeline,
    assembly_texture_layout: wgpu::BindGroupLayout,
    assembly_uniform_group: wgpu::BindGroup,
    assembly_uniforms: wgpu::Buffer,
    /// The bloom's stand-in when bloom is off.
    dummy_hdr: Target,
    /// The painted field's stand-in (the overlays never sample it).
    dummy_field: Target,
}

impl Display {
    /// A display of `size` pixels presenting into `format` (a non-sRGB
    /// format: the tone curve's output is already display-referred).
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: [u32; 2],
        format: wgpu::TextureFormat,
    ) -> Display {
        let fragment = wgpu::ShaderStages::FRAGMENT;
        let vertex_fragment = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let hdr = target(device, "hdr", size, HDR_FORMAT);
        let accum = target(device, "accum", size, HDR_FORMAT);
        let sampler_ = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("hdr linear clamp"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        // Particles.
        let particle_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("cam brush"),
            entries: &[
                uniform_entry(0, vertex_fragment, None),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let module = shader(device, "camBrush", shaders::CAM_BRUSH);
        let particle_pipeline = pipeline(
            device,
            "camera particles",
            &[&particle_layout],
            &module,
            "vs_main",
            HDR_FORMAT,
            Some(ADD),
        );
        let brush_uniforms = uniforms(
            device,
            "cam brush uniforms",
            d::CAM_BRUSH_UNIFORM_SIZE as u64,
        );

        // The trail field.
        let trail_uniform_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("camera view"),
                entries: &[uniform_entry(0, fragment, None)],
            });
        let trail_texture_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("camera canvas"),
                entries: &[texture(0, fragment), sampler(1, fragment)],
            });
        let module = shader(device, "camera", shaders::CAMERA);
        let trail_pipeline = pipeline(
            device,
            "camera trail",
            &[&trail_uniform_layout, &trail_texture_layout],
            &module,
            "fullscreen_vs",
            HDR_FORMAT,
            None,
        );
        let view_uniforms = uniforms(
            device,
            "camera view uniforms",
            d::CAMERA_VIEW_UNIFORM_SIZE as u64,
        );
        let trail_uniform_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("camera view"),
            layout: &trail_uniform_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: view_uniforms.as_entire_binding(),
            }],
        });

        // The accumulator.
        let accum_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("accumulate"),
            entries: &[
                uniform_entry(0, fragment, None),
                texture(1, fragment),
                sampler(2, fragment),
            ],
        });
        let module = shader(device, "accumulate", shaders::ACCUMULATE);
        let accum_pipeline = pipeline(
            device,
            "accumulate",
            &[&accum_layout],
            &module,
            "fullscreen_vs",
            HDR_FORMAT,
            Some(ADD),
        );
        let accum_uniforms = uniforms(
            device,
            "accumulate uniforms",
            d::ACCUMULATE_UNIFORM_SIZE as u64,
        );
        let accum_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("accumulate"),
            layout: &accum_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: accum_uniforms.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&hdr.view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&sampler_),
                },
            ],
        });

        // Bloom.
        let bloom_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bloom"),
            entries: &[
                uniform_entry(0, fragment, Some(d::BLOOM_UNIFORM_SIZE)),
                texture(1, fragment),
                sampler(2, fragment),
            ],
        });
        let module = shader(device, "bloomDownsample", shaders::BLOOM_DOWNSAMPLE);
        let bloom_down_pipeline = pipeline(
            device,
            "bloom downsample",
            &[&bloom_layout],
            &module,
            "fullscreen_vs",
            HDR_FORMAT,
            None,
        );
        let module = shader(device, "bloomUpsample", shaders::BLOOM_UPSAMPLE);
        let bloom_up_pipeline = pipeline(
            device,
            "bloom upsample",
            &[&bloom_layout],
            &module,
            "fullscreen_vs",
            HDR_FORMAT,
            Some(ADD),
        );
        let align = u64::from(device.limits().min_uniform_buffer_offset_alignment);
        let bloom_stride = (d::BLOOM_UNIFORM_SIZE as u64).div_ceil(align) * align;
        let bloom_mips = d::bloom_sizes(size[0], size[1])
            .iter()
            .enumerate()
            .map(|(i, &s)| (target(device, &format!("bloom mip {i}"), s, HDR_FORMAT), s))
            .collect();
        let bloom_down_uniforms = uniforms(
            device,
            "bloom down uniforms",
            bloom_stride * BLOOM_LEVELS as u64,
        );
        let bloom_up_uniforms = uniforms(
            device,
            "bloom up uniforms",
            bloom_stride * BLOOM_LEVELS as u64,
        );

        // Frame assembly.
        let assembly_uniform_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("frame assembly uniforms"),
                entries: &[uniform_entry(0, fragment, None)],
            });
        let assembly_texture_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("frame assembly textures"),
                entries: &[
                    texture(0, fragment),
                    texture(1, fragment),
                    texture(2, fragment),
                    sampler(3, fragment),
                ],
            });
        let module = shader(device, "frameAssembly", shaders::FRAME_ASSEMBLY);
        let assembly_pipeline = pipeline(
            device,
            "frame assembly",
            &[&assembly_uniform_layout, &assembly_texture_layout],
            &module,
            "fullscreen_vs",
            format,
            None,
        );
        let assembly_uniforms = uniforms(
            device,
            "frame assembly uniforms",
            d::FRAME_ASSEMBLY_UNIFORM_SIZE as u64,
        );
        let assembly_uniform_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("frame assembly uniforms"),
            layout: &assembly_uniform_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: assembly_uniforms.as_entire_binding(),
            }],
        });

        Display {
            device: device.clone(),
            queue: queue.clone(),
            mode: Mode::Particles,
            size,
            dummy_hdr: target(device, "bloom stand-in", [1, 1], HDR_FORMAT),
            dummy_field: target(
                device,
                "field stand-in",
                [1, 1],
                wgpu::TextureFormat::Rgba16Float,
            ),
            hdr,
            accum,
            sampler: sampler_,
            samples_taken: 0,
            direct: true,
            particle_pipeline,
            particle_layout,
            brush_uniforms,
            trail_pipeline,
            trail_texture_layout,
            trail_uniform_group,
            view_uniforms,
            accum_pipeline,
            accum_group,
            accum_uniforms,
            bloom_down_pipeline,
            bloom_up_pipeline,
            bloom_layout,
            bloom_mips,
            bloom_down_uniforms,
            bloom_up_uniforms,
            bloom_stride,
            assembly_pipeline,
            assembly_texture_layout,
            assembly_uniform_group,
            assembly_uniforms,
        }
    }

    /// The target's size in pixels.
    pub fn size(&self) -> [u32; 2] {
        self.size
    }

    /// Start a frame of `samples` renders of `config`'s particles through
    /// `view` (`beginFrame`).
    pub fn begin_frame(&mut self, view: &View, config: &SimulationConfig, samples: u32) {
        self.samples_taken = 0;
        self.direct = samples <= 1;
        self.queue
            .write_buffer(&self.view_uniforms, 0, &d::pack_camera_view(view));
        self.queue
            .write_buffer(&self.brush_uniforms, 0, &d::pack_cam_brush(view, config));
        self.queue
            .write_buffer(&self.accum_uniforms, 0, &d::pack_accumulate(samples));
    }

    /// Clear the accumulator, when blurring (`clearAccumulator`).
    pub fn clear_accumulator(&self, encoder: &mut wgpu::CommandEncoder) {
        if self.direct {
            return;
        }
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("accumulate clear"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.accum.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: BLACK,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    }

    /// Take one render of `simulation` (`render`), and add it to the
    /// accumulator when blurring.
    pub fn render(&mut self, encoder: &mut wgpu::CommandEncoder, simulation: &Simulation) {
        match self.mode {
            Mode::Particles => {
                let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("cam brush"),
                    layout: &self.particle_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: self.brush_uniforms.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: simulation.entities().as_entire_binding(),
                        },
                    ],
                });
                draw(
                    encoder,
                    "camera particles",
                    &self.hdr.view,
                    BLACK,
                    &self.particle_pipeline,
                    &[(&group, &[])],
                    simulation.entity_count(),
                );
            }
            Mode::Trail => {
                let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("camera canvas"),
                    layout: &self.trail_texture_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(simulation.canvas()),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&self.sampler),
                        },
                    ],
                });
                draw(
                    encoder,
                    "camera trail",
                    &self.hdr.view,
                    BLACK,
                    &self.trail_pipeline,
                    &[(&self.trail_uniform_group, &[]), (&group, &[])],
                    1,
                );
            }
        }
        if !self.direct {
            draw(
                encoder,
                "accumulate",
                &self.accum.view,
                wgpu::LoadOp::Load,
                &self.accum_pipeline,
                &[(&self.accum_group, &[])],
                1,
            );
        }
        self.samples_taken += 1;
    }

    /// Bloom, expose, tone-map into `target` (`Assembler.present`).
    pub fn present(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        view: &View,
        look: &Look,
    ) {
        if self.samples_taken == 0 {
            return;
        }
        let source = if self.direct {
            &self.hdr.view
        } else {
            &self.accum.view
        };
        let bloomed = look.bloom && look.bloom_intensity > 0.0;
        if bloomed {
            self.bloom(encoder, source, look);
        }
        self.queue.write_buffer(
            &self.assembly_uniforms,
            0,
            &d::pack_frame_assembly(view, look, bloomed, self.direct),
        );
        let bloom = if bloomed {
            &self.bloom_mips[0].0.view
        } else {
            &self.dummy_hdr.view
        };
        let textures = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("frame assembly textures"),
            layout: &self.assembly_texture_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(source),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(bloom),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&self.dummy_field.view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        draw(
            encoder,
            "frame assembly",
            target,
            BLACK,
            &self.assembly_pipeline,
            &[(&self.assembly_uniform_group, &[]), (&textures, &[])],
            1,
        );
    }

    /// The bloom chain (`Bloom.process`): threshold and halve five times,
    /// then tent-upsample back, adding into each larger level. Leaves the
    /// result in the first level.
    fn bloom(&self, encoder: &mut wgpu::CommandEncoder, source: &wgpu::TextureView, look: &Look) {
        let stride = self.bloom_stride as usize;
        let mut down = vec![0; stride * BLOOM_LEVELS];
        let mut up = vec![0; stride * BLOOM_LEVELS];
        for i in 0..BLOOM_LEVELS {
            let src = if i == 0 {
                self.size
            } else {
                self.bloom_mips[i - 1].1
            };
            down[i * stride..i * stride + d::BLOOM_UNIFORM_SIZE]
                .copy_from_slice(&d::pack_bloom_down(src, look.bloom_threshold, i == 0));
            up[i * stride..i * stride + d::BLOOM_UNIFORM_SIZE]
                .copy_from_slice(&d::pack_bloom_up(self.bloom_mips[i].1, look.bloom_radius));
        }
        self.queue.write_buffer(&self.bloom_down_uniforms, 0, &down);
        self.queue.write_buffer(&self.bloom_up_uniforms, 0, &up);

        let group = |uniforms: &wgpu::Buffer, texture: &wgpu::TextureView| {
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("bloom"),
                layout: &self.bloom_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: uniforms,
                            offset: 0,
                            size: wgpu::BufferSize::new(d::BLOOM_UNIFORM_SIZE as u64),
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(texture),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            })
        };
        for i in 0..BLOOM_LEVELS {
            let src = if i == 0 {
                source
            } else {
                &self.bloom_mips[i - 1].0.view
            };
            let g = group(&self.bloom_down_uniforms, src);
            draw(
                encoder,
                "bloom down",
                &self.bloom_mips[i].0.view,
                BLACK,
                &self.bloom_down_pipeline,
                &[(&g, &[(i * stride) as u32])],
                1,
            );
        }
        // `Load`: the upsample adds into what the downsample left there.
        for i in (1..BLOOM_LEVELS).rev() {
            let g = group(&self.bloom_up_uniforms, &self.bloom_mips[i].0.view);
            draw(
                encoder,
                "bloom up",
                &self.bloom_mips[i - 1].0.view,
                wgpu::LoadOp::Load,
                &self.bloom_up_pipeline,
                &[(&g, &[(i * stride) as u32])],
                1,
            );
        }
    }
}
