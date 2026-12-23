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

/// Ours: a target the bloom's compute pass can also write (storage).
fn storage_target(device: &wgpu::Device, label: &str, size: [u32; 2]) -> Target {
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
        format: HDR_FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    Target {
        _texture: texture,
        view,
    }
}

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
    label: &'static str,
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
        timestamp_writes: crate::timing::render(label),
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(pipeline);
    for (i, (group, offsets)) in groups.iter().enumerate() {
        pass.set_bind_group(i as u32, *group, offsets);
    }
    pass.draw(0..4, 0..instances);
}

/// Ours: the colour field's grid for a canvas: one cell per
/// `FIELD_CELL` (8) texels, as `camBrushUniforms.wgsl` reckons it.
fn field_dims(canvas: [u32; 2]) -> [u32; 2] {
    canvas.map(|c| c.div_ceil(8).max(1))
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
    /// The colours particles are drawn in; none: the HSV wheel (upstream's
    /// rainbow).
    pub palette: Option<fluoddity_core::palette::Palette>,
    /// Ours: the hue tilt (turns either way across the desk; 0 off).
    pub hue_tilt: f32,
    /// Ours: the colour merge's strength (0 off, up to 1): particles take
    /// the circular mean of the colours around them (`colourField.wgsl`).
    pub merge_colours: f32,
    size: [u32; 2],
    /// Ours: pixels rendered past each edge (the glow's reach).
    margin: u32,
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
    /// Ours: the colour field's pass, and the field (sized for a canvas).
    field_pipeline: wgpu::ComputePipeline,
    field_layout: wgpu::BindGroupLayout,
    field: Option<([u32; 2], wgpu::Buffer)>,
    trail_pipeline: wgpu::RenderPipeline,
    trail_texture_layout: wgpu::BindGroupLayout,
    trail_uniform_group: wgpu::BindGroup,
    view_uniforms: wgpu::Buffer,
    accum_pipeline: wgpu::RenderPipeline,
    accum_group: wgpu::BindGroup,
    accum_uniforms: wgpu::Buffer,

    /// The sprites' group, for the entity buffer it was built on: rebuilt
    /// only when a new simulation comes (a display outlives several); and
    /// the colour field's pass's, likewise.
    particle_group: Option<(wgpu::Buffer, wgpu::BindGroup)>,
    field_group: Option<(wgpu::Buffer, wgpu::BindGroup)>,
    /// The trail view's groups, one per canvas it has shown (the
    /// simulation's two; emptied when a new simulation's canvas comes, so
    /// never more than two).
    trail_groups: Vec<(wgpu::TextureView, wgpu::BindGroup)>,

    /// Ours: the bloom chain as compute dispatches in one compute pass
    /// (`bloomCompute.wgsl`): nine render passes cost the CPU ~0.6 ms a
    /// frame in wgpu and Metal, whatever their size.
    bloom_down_pipeline: wgpu::ComputePipeline,
    bloom_up_pipeline: wgpu::ComputePipeline,
    /// The downsampled levels.
    bloom_mips: Vec<(Target, [u32; 2])>,
    /// Ours: the upsampled levels, `bloom_ups[i]` = level i plus the
    /// upsample of the next (the render path added into `bloom_mips[i]`);
    /// `bloom_ups[0]` is the bloom.
    _bloom_ups: Vec<Target>,
    bloom_down_uniforms: wgpu::Buffer,
    bloom_up_uniforms: wgpu::Buffer,
    bloom_stride: u64,
    /// The (threshold, radius) the bloom uniforms hold.
    bloom_written: Option<(f32, f32)>,
    /// The downsample groups, `[direct][level]`: level 0 reads the frame
    /// (the HDR target itself when `direct`, else the accumulator).
    bloom_down_groups: [Vec<wgpu::BindGroup>; 2],
    /// The upsample groups, by the level they read (1 to the last).
    bloom_up_groups: Vec<wgpu::BindGroup>,

    assembly_pipeline: wgpu::RenderPipeline,
    assembly_uniform_group: wgpu::BindGroup,
    assembly_uniforms: wgpu::Buffer,
    /// Frame assembly's texture groups, `[direct][bloomed]`.
    assembly_groups: [[wgpu::BindGroup; 2]; 2],
    /// The bloom's stand-in when bloom is off, and the painted field's
    /// (the overlays never sample it); held for the groups above.
    _dummies: [Target; 2],

    /// Ours: the caption laid over the frame (`subtitle.wgsl`), its group
    /// and size in pixels, and how opaque it shows (0: not drawn).
    subtitle_pipeline: wgpu::RenderPipeline,
    subtitle_layout: wgpu::BindGroupLayout,
    subtitle_uniforms: wgpu::Buffer,
    subtitle: Option<(wgpu::BindGroup, [u32; 2])>,
    /// The caption `subtitle` holds.
    caption: Option<fluoddity_core::subtitles::Caption>,
    /// The caption's opacity this frame, 0..1.
    pub subtitle_opacity: f32,

    /// Ours: the page turn between worlds (`pageTurn.wgsl`): the old
    /// world's last frame (the sheet) and its group.
    page_pipeline: wgpu::RenderPipeline,
    page_layout: wgpu::BindGroupLayout,
    page_uniforms: wgpu::Buffer,
    page: Option<(Target, wgpu::BindGroup)>,
    /// How far the page has turned, 0..1; none: no page.
    pub page_turn: Option<f32>,
    /// Ours: rings on the water between worlds (`ripples.wgsl`), over the
    /// same sheet: the pipeline, its layout and uniforms, and the new
    /// world's frame (fresh) with the group binding both pictures.
    ripple_pipeline: wgpu::RenderPipeline,
    ripple_layout: wgpu::BindGroupLayout,
    ripple_uniforms: wgpu::Buffer,
    fresh: Option<(Target, wgpu::BindGroup)>,
    /// This frame's water, in this screen's pixels; none: no rings (a
    /// page turn, if any, instead).
    pub ripples: Option<Ripples>,
    /// The target format (the sheet is drawn in it).
    format: wgpu::TextureFormat,
}

/// Pixels rendered past each edge of a screen of `size`: a twentieth of
/// its longer side (the bloom's widest level, a 32nd of the picture, reaches
/// a few of its texels), at least 32. On one screen too: its outer edges
/// see the world past them (it wraps), and one path is simpler.
fn margin_for(size: [u32; 2]) -> u32 {
    (size[0].max(size[1]) / 20).max(32)
}

/// The page turn's cylinder radius, as a share of the screen's diagonal.
const PAGE_RADIUS: f32 = 0.06;

use fluoddity_core::ripples::MAX_DROPS;

/// Rings on the water between worlds, on one screen, in its pixels (y
/// down): `ripples.wgsl`'s uniforms.
#[derive(Debug, Clone, PartialEq)]
pub struct Ripples {
    /// Each drop: centre x, y, its leading ring's radius (0 or less: not
    /// fallen yet), its strength 0..1. At most [`MAX_DROPS`].
    pub drops: Vec<[f32; 4]>,
    /// The leading rings' wavelength.
    pub wavelength: f32,
    /// A drop's train of rings, from its leading ring to its last.
    pub train: f32,
    /// Refraction: pixels the pictures move per unit of the water's slope.
    pub refraction: f32,
    /// The highlights' strength.
    pub highlight: f32,
    /// The water's calm: 0 moving, 1 still (the new world as it is).
    pub calm: f32,
    /// The old world's brightness (it fades to black as it is washed).
    pub fading: f32,
    /// How far a leading ring moves in a frame (rings that would strobe
    /// fade).
    pub step: f32,
}

impl Ripples {
    fn bytes(&self, size: [u32; 2]) -> Vec<u8> {
        let n = self.drops.len().min(MAX_DROPS);
        let mut values = vec![
            size[0] as f32,
            size[1] as f32,
            n as f32,
            self.calm,
            self.wavelength,
            self.train,
            self.refraction,
            self.highlight,
            self.fading,
            self.step,
            0.0,
            0.0,
        ];
        for i in 0..MAX_DROPS {
            values.extend(self.drops.get(i).filter(|_| i < n).unwrap_or(&[0.0; 4]));
        }
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }
}

/// Premultiplied "over" blending: the caption's colour plus what shows
/// through it.
const OVER: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
};

/// The caption's letter size, as a share of the screen's height (the
/// owner: 4.5 % rendered names too big, "10 % smaller").
const CAPTION_SIZE: f32 = 0.0405;
/// The caption's widest, as a share of the screen's width.
const CAPTION_WIDTH: f32 = 0.9;
/// The caption's baseline region: its bottom this share of the height up
/// from the screen's bottom.
const CAPTION_BOTTOM: f32 = 0.08;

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
        // Ours: the world is rendered and bloomed with a margin round the
        // screen (`View::with_margin`), the screen's own part assembled.
        let margin = margin_for(size);
        let rendered = [size[0] + 2 * margin, size[1] + 2 * margin];
        let hdr = target(device, "hdr", rendered, HDR_FORMAT);
        let accum = target(device, "accum", rendered, HDR_FORMAT);
        let sampler_ = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("hdr linear clamp"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        // Ours: the caption overlay.
        let subtitle_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("subtitle"),
            entries: &[
                uniform_entry(0, vertex_fragment, None),
                texture(1, fragment),
                sampler(2, fragment),
            ],
        });
        let module = shader(device, "subtitle", shaders::SUBTITLE);
        let subtitle_pipeline = pipeline(
            device,
            "subtitle",
            &[&subtitle_layout],
            &module,
            "vs_main",
            format,
            Some(OVER),
        );
        let subtitle_uniforms = uniforms(device, "subtitle uniforms", 32);

        // Ours: the page turn.
        let page_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("page turn"),
            entries: &[
                uniform_entry(0, fragment, None),
                texture(1, fragment),
                sampler(2, fragment),
            ],
        });
        let module = shader(device, "pageTurn", shaders::PAGE_TURN);
        let page_pipeline = pipeline(
            device,
            "page turn",
            &[&page_layout],
            &module,
            "vs_main",
            format,
            Some(OVER),
        );
        let page_uniforms = uniforms(device, "page turn uniforms", 32);

        // Ours: rings on the water.
        let ripple_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ripples"),
            entries: &[
                uniform_entry(0, fragment, None),
                texture(1, fragment),
                texture(2, fragment),
                sampler(3, fragment),
            ],
        });
        let module = shader(device, "ripples", shaders::RIPPLES);
        let ripple_pipeline = pipeline(
            device,
            "ripples",
            &[&ripple_layout],
            &module,
            "vs_main",
            format,
            None,
        );
        let ripple_uniforms = uniforms(device, "ripple uniforms", 48 + 16 * MAX_DROPS as u64);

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
                // Ours: the colour field.
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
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

        // Ours: the colour field (the colour merge).
        let compute = wgpu::ShaderStages::COMPUTE;
        let storage_entry = |binding, read_only| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: compute,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let field_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("colour field"),
            entries: &[
                uniform_entry(0, compute, None),
                storage_entry(1, true),
                storage_entry(2, false),
            ],
        });
        let module = shader(device, "colourField", shaders::COLOUR_FIELD);
        let field_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("colour field"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("colour field"),
                    bind_group_layouts: &[Some(&field_layout)],
                    immediate_size: 0,
                }),
            ),
            module: &module,
            entry_point: Some("cs_main"),
            compilation_options: Default::default(),
            cache: None,
        });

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
        let compute = wgpu::ShaderStages::COMPUTE;
        let bloom_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bloom"),
            entries: &[
                uniform_entry(0, compute, Some(d::BLOOM_UNIFORM_SIZE)),
                texture(1, compute),
                sampler(2, compute),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: compute,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: HDR_FORMAT,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
                texture(4, compute),
            ],
        });
        let module = shader(device, "bloomCompute", shaders::BLOOM_COMPUTE);
        let bloom_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("bloom"),
                bind_group_layouts: &[Some(&bloom_layout)],
                immediate_size: 0,
            });
        let bloom_compute = |entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("bloom"),
                layout: Some(&bloom_pipeline_layout),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let bloom_down_pipeline = bloom_compute("cs_down");
        let bloom_up_pipeline = bloom_compute("cs_up");
        let align = u64::from(device.limits().min_uniform_buffer_offset_alignment);
        let bloom_stride = (d::BLOOM_UNIFORM_SIZE as u64).div_ceil(align) * align;
        let bloom_mips: Vec<(Target, [u32; 2])> = d::bloom_sizes(rendered[0], rendered[1])
            .iter()
            .enumerate()
            .map(|(i, &s)| (storage_target(device, &format!("bloom mip {i}"), s), s))
            .collect();
        let bloom_ups: Vec<Target> = bloom_mips[..BLOOM_LEVELS - 1]
            .iter()
            .enumerate()
            .map(|(i, &(_, s))| storage_target(device, &format!("bloom up {i}"), s))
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

        let dummy_hdr = target(device, "bloom stand-in", [1, 1], HDR_FORMAT);
        let dummy_field = target(
            device,
            "field stand-in",
            [1, 1],
            wgpu::TextureFormat::Rgba16Float,
        );
        let bloom_group = |uniforms: &wgpu::Buffer,
                           source: &wgpu::TextureView,
                           out: &wgpu::TextureView,
                           base: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("bloom"),
                layout: &bloom_layout,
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
                        resource: wgpu::BindingResource::TextureView(source),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&sampler_),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(out),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(base),
                    },
                ],
            })
        };
        // [accumulator, hdr]: the frame's source by `direct`.
        let sources = [&accum.view, &hdr.view];
        // A downsample reads no base: any texture it does not write will do.
        let bloom_down_groups = sources.map(|source| {
            (0..BLOOM_LEVELS)
                .map(|i| {
                    let src = if i == 0 {
                        source
                    } else {
                        &bloom_mips[i - 1].0.view
                    };
                    bloom_group(
                        &bloom_down_uniforms,
                        src,
                        &bloom_mips[i].0.view,
                        &dummy_hdr.view,
                    )
                })
                .collect()
        });
        // Upsample i reads level i (the last one downsampled, the others as
        // upsampled) and adds it into level i - 1.
        let bloom_up_groups = (1..BLOOM_LEVELS)
            .map(|i| {
                let src = if i == BLOOM_LEVELS - 1 {
                    &bloom_mips[i].0.view
                } else {
                    &bloom_ups[i].view
                };
                bloom_group(
                    &bloom_up_uniforms,
                    src,
                    &bloom_ups[i - 1].view,
                    &bloom_mips[i - 1].0.view,
                )
            })
            .collect();
        let assembly_groups = sources.map(|source| {
            [&dummy_hdr.view, &bloom_ups[0].view].map(|bloom| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("frame assembly textures"),
                    layout: &assembly_texture_layout,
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
                            resource: wgpu::BindingResource::TextureView(&dummy_field.view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::Sampler(&sampler_),
                        },
                    ],
                })
            })
        });

        Display {
            device: device.clone(),
            queue: queue.clone(),
            mode: Mode::Particles,
            palette: None,
            hue_tilt: 0.0,
            merge_colours: 0.0,
            size,
            margin,
            hdr,
            accum,
            sampler: sampler_,
            subtitle_pipeline,
            subtitle_layout,
            subtitle_uniforms,
            subtitle: None,
            caption: None,
            subtitle_opacity: 0.0,
            page_pipeline,
            page_layout,
            page_uniforms,
            page: None,
            page_turn: None,
            ripple_pipeline,
            ripple_layout,
            ripple_uniforms,
            fresh: None,
            ripples: None,
            format,
            samples_taken: 0,
            direct: true,
            particle_pipeline,
            particle_layout,
            brush_uniforms,
            field_pipeline,
            field_layout,
            field: None,
            trail_pipeline,
            trail_texture_layout,
            trail_uniform_group,
            view_uniforms,
            accum_pipeline,
            accum_group,
            accum_uniforms,
            particle_group: None,
            field_group: None,
            trail_groups: Vec::new(),
            bloom_down_pipeline,
            bloom_up_pipeline,
            bloom_mips,
            _bloom_ups: bloom_ups,
            bloom_down_uniforms,
            bloom_up_uniforms,
            bloom_stride,
            bloom_written: None,
            bloom_down_groups,
            bloom_up_groups,
            assembly_pipeline,
            assembly_uniform_group,
            assembly_uniforms,
            assembly_groups,
            _dummies: [dummy_hdr, dummy_field],
        }
    }

    /// The target's size in pixels.
    pub fn size(&self) -> [u32; 2] {
        self.size
    }

    /// The size rendered: the target's and the margin round it.
    fn rendered_size(&self) -> [u32; 2] {
        [
            self.size[0] + 2 * self.margin,
            self.size[1] + 2 * self.margin,
        ]
    }

    /// The capture remap that assembles the screen's own part of the
    /// picture rendered with a margin.
    fn capture(&self) -> [f32; 4] {
        let [rw, rh] = self.rendered_size().map(|v| v as f32);
        let m = self.margin as f32;
        [
            self.size[0] as f32 / rw,
            self.size[1] as f32 / rh,
            m / rw,
            m / rh,
        ]
    }

    /// Start a frame of `samples` renders of `config`'s particles through
    /// `view` (`beginFrame`), each slot coloured as `slots` says (several
    /// species; empty: all as `config`).
    pub fn begin_frame(
        &mut self,
        view: &View,
        config: &SimulationConfig,
        slots: &[SimulationConfig],
        samples: u32,
    ) {
        self.samples_taken = 0;
        self.direct = samples <= 1;
        let view = &view.with_margin(self.margin);
        self.queue
            .write_buffer(&self.view_uniforms, 0, &d::pack_camera_view(view));
        let mut brush =
            d::pack_cam_brush(view, config, slots, self.palette.as_ref(), self.hue_tilt);
        d::set_colour_merge(&mut brush, self.merge_colours);
        self.queue.write_buffer(&self.brush_uniforms, 0, &brush);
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
                let entities = simulation.entities();
                // Ours: the colour field, sized for the canvas (a few
                // bytes when no merge is drawn: the binding needs one).
                let dims = if self.merge_colours > 0.0 {
                    field_dims(simulation.canvas_size())
                } else {
                    [1, 1]
                };
                if self.field.as_ref().is_none_or(|(d, _)| *d != dims) {
                    let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("colour field"),
                        size: u64::from(dims[0] * dims[1]) * 12,
                        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                    self.field = Some((dims, buffer));
                    self.particle_group = None;
                    self.field_group = None;
                }
                let Some((_, field)) = &self.field else {
                    return;
                };
                if self.merge_colours > 0.0 {
                    if self.field_group.as_ref().is_none_or(|(b, _)| b != entities) {
                        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("colour field"),
                            layout: &self.field_layout,
                            entries: &[
                                wgpu::BindGroupEntry {
                                    binding: 0,
                                    resource: self.brush_uniforms.as_entire_binding(),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 1,
                                    resource: entities.as_entire_binding(),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 2,
                                    resource: field.as_entire_binding(),
                                },
                            ],
                        });
                        self.field_group = Some((entities.clone(), group));
                    }
                    if let Some((_, group)) = &self.field_group {
                        encoder.clear_buffer(field, 0, None);
                        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                            label: Some("colour field"),
                            timestamp_writes: crate::timing::compute("colour field"),
                        });
                        pass.set_pipeline(&self.field_pipeline);
                        pass.set_bind_group(0, group, &[]);
                        pass.dispatch_workgroups(simulation.entity_count().div_ceil(64), 1, 1);
                    }
                }
                if self
                    .particle_group
                    .as_ref()
                    .is_none_or(|(b, _)| b != entities)
                {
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
                                resource: entities.as_entire_binding(),
                            },
                            wgpu::BindGroupEntry {
                                binding: 2,
                                resource: field.as_entire_binding(),
                            },
                        ],
                    });
                    self.particle_group = Some((entities.clone(), group));
                }
                let Some((_, group)) = &self.particle_group else {
                    return;
                };
                draw(
                    encoder,
                    "camera particles",
                    &self.hdr.view,
                    BLACK,
                    &self.particle_pipeline,
                    &[(group, &[])],
                    simulation.entity_count(),
                );
            }
            Mode::Trail => {
                let canvas = simulation.canvas();
                if !self.trail_groups.iter().any(|(v, _)| v == canvas) {
                    if self.trail_groups.len() >= 2 {
                        self.trail_groups.clear();
                    }
                    let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("camera canvas"),
                        layout: &self.trail_texture_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::TextureView(canvas),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::Sampler(&self.sampler),
                            },
                        ],
                    });
                    self.trail_groups.push((canvas.clone(), group));
                }
                let Some((_, group)) = self.trail_groups.iter().find(|(v, _)| v == canvas) else {
                    return;
                };
                draw(
                    encoder,
                    "camera trail",
                    &self.hdr.view,
                    BLACK,
                    &self.trail_pipeline,
                    &[(&self.trail_uniform_group, &[]), (group, &[])],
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
        if self.ripples.is_some()
            && let Some(fresh) = self.fresh_target()
        {
            // The new world into fresh, then both through the water.
            self.assemble(encoder, &fresh, view, look);
            self.draw_ripples(encoder, target);
        } else {
            self.assemble(encoder, target, view, look);
            self.draw_page(encoder, target);
        }
        self.draw_subtitle(encoder, target);
    }

    /// The frame rendered so far, bloomed and tone-mapped into `target`.
    fn assemble(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        view: &View,
        look: &Look,
    ) {
        let bloomed = look.bloom && look.bloom_intensity > 0.0;
        if bloomed {
            self.bloom(encoder, look);
        }
        self.queue.write_buffer(
            &self.assembly_uniforms,
            0,
            &d::pack_frame_assembly(
                &view.with_margin(self.margin),
                look,
                bloomed,
                self.direct,
                self.capture(),
                self.size[1],
            ),
        );
        let textures = &self.assembly_groups[usize::from(self.direct)][usize::from(bloomed)];
        draw(
            encoder,
            "frame assembly",
            target,
            BLACK,
            &self.assembly_pipeline,
            &[(&self.assembly_uniform_group, &[]), (textures, &[])],
            1,
        );
    }

    /// Keep the last frame (as it was presented, without its caption) as
    /// the sheet a page turn lifts off; the caller submits before the next
    /// frame begins.
    pub fn keep_page(&mut self, encoder: &mut wgpu::CommandEncoder, view: &View, look: &Look) {
        if self.samples_taken == 0 {
            return;
        }
        // A display keeps its size (a resize makes a new one): the sheet is
        // made once.
        let (sheet, group) = self.page.take().unwrap_or_else(|| {
            let sheet = target(&self.device, "page", self.size, self.format);
            let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("page turn"),
                layout: &self.page_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.page_uniforms.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&sheet.view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            });
            (sheet, group)
        });
        self.assemble(encoder, &sheet.view, view, look);
        self.page = Some((sheet, group));
    }

    /// The fresh picture's view (made once, with the group that binds it
    /// and the sheet; a display keeps its size); none before a sheet is
    /// kept.
    fn fresh_target(&mut self) -> Option<wgpu::TextureView> {
        if self.fresh.is_none() {
            let (sheet, _) = self.page.as_ref()?;
            let fresh = target(&self.device, "fresh", self.size, self.format);
            let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("ripples"),
                layout: &self.ripple_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.ripple_uniforms.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&sheet.view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&fresh.view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            });
            self.fresh = Some((fresh, group));
        }
        self.fresh.as_ref().map(|(t, _)| t.view.clone())
    }

    /// The sheet and the fresh picture through the water, into `target`.
    fn draw_ripples(&self, encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView) {
        let (Some(ripples), Some((_, group))) = (&self.ripples, &self.fresh) else {
            return;
        };
        self.queue
            .write_buffer(&self.ripple_uniforms, 0, &ripples.bytes(self.size));
        draw(
            encoder,
            "ripples",
            target,
            BLACK,
            &self.ripple_pipeline,
            &[(group, &[])],
            1,
        );
    }

    /// The sheet over `target`, turned `page_turn` of the way: its corner
    /// lifted at the bottom left, rolling toward the top right.
    fn draw_page(&self, encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView) {
        let (Some((_, group)), Some(turn)) = (&self.page, self.page_turn) else {
            return;
        };
        if turn >= 1.0 {
            return;
        }
        let [w, h] = self.size.map(|v| v as f32);
        let diagonal = w.hypot(h).max(1.0);
        let dir = [w / diagonal, -h / diagonal];
        let radius = PAGE_RADIUS * diagonal;
        // From before the corner to past the far one, cylinder and all.
        let t = turn.clamp(0.0, 1.0);
        let eased = t * t * (3.0 - 2.0 * t);
        let fold = eased * (diagonal + 2.0 * radius);
        let values = [w, h, 0.0, h, dir[0], dir[1], fold, radius];
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        self.queue.write_buffer(&self.page_uniforms, 0, &bytes);
        draw(
            encoder,
            "page turn",
            target,
            wgpu::LoadOp::Load,
            &self.page_pipeline,
            &[(group, &[])],
            1,
        );
    }

    /// Show `caption` from the next frame (rasterised for this screen:
    /// letters [`CAPTION_SIZE`] of its height, narrowed to fit), or none;
    /// the one it holds already costs nothing.
    pub fn set_caption(&mut self, caption: Option<&fluoddity_core::subtitles::Caption>) {
        use fluoddity_core::subtitles::rasterise;
        if self.caption.as_ref() == caption {
            return;
        }
        self.caption = caption.cloned();
        self.subtitle = None;
        let Some(caption) = caption else { return };
        let mut size = (self.size[1] as f32 * CAPTION_SIZE).max(12.0);
        let Some(mut image) = rasterise(caption, size) else {
            return;
        };
        let widest = self.size[0] as f32 * CAPTION_WIDTH;
        if image.width as f32 > widest {
            size *= widest / image.width as f32;
            let Some(narrower) = rasterise(caption, size) else {
                return;
            };
            image = narrower;
        }
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("caption"),
            size: wgpu::Extent3d {
                width: image.width,
                height: image.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.queue.write_texture(
            texture.as_image_copy(),
            &image.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(image.width * 4),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: image.width,
                height: image.height,
                depth_or_array_layers: 1,
            },
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("subtitle"),
            layout: &self.subtitle_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.subtitle_uniforms.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        self.subtitle = Some((group, [image.width, image.height]));
    }

    /// The caption over `target`, centred low, pixel for pixel.
    fn draw_subtitle(&self, encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView) {
        let Some((group, [w, h])) = &self.subtitle else {
            return;
        };
        if self.subtitle_opacity <= 0.0 {
            return;
        }
        let [sw, sh] = self.size.map(|v| v as f32);
        let x0 = ((sw - *w as f32) / 2.0).floor();
        let bottom = (sh * (1.0 - CAPTION_BOTTOM)).floor();
        let top = bottom - *h as f32;
        let clip_x = |x: f32| x / sw * 2.0 - 1.0;
        let clip_y = |y: f32| 1.0 - y / sh * 2.0;
        let values = [
            clip_x(x0),
            clip_y(bottom),
            clip_x(x0 + *w as f32),
            clip_y(top),
            self.subtitle_opacity.clamp(0.0, 1.0),
            0.0,
            0.0,
            0.0,
        ];
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        self.queue.write_buffer(&self.subtitle_uniforms, 0, &bytes);
        draw(
            encoder,
            "subtitle",
            target,
            wgpu::LoadOp::Load,
            &self.subtitle_pipeline,
            &[(group, &[])],
            1,
        );
    }

    /// The bloom chain (`Bloom.process`): threshold and halve five times,
    /// then tent-upsample back, adding into each larger level. Leaves the
    /// result in the first level.
    fn bloom(&mut self, encoder: &mut wgpu::CommandEncoder, look: &Look) {
        let stride = self.bloom_stride as usize;
        let settings = (look.bloom_threshold, look.bloom_radius);
        if self.bloom_written != Some(settings) {
            let mut down = vec![0; stride * BLOOM_LEVELS];
            let mut up = vec![0; stride * BLOOM_LEVELS];
            for i in 0..BLOOM_LEVELS {
                let src = if i == 0 {
                    self.rendered_size()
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
            self.bloom_written = Some(settings);
        }
        let down = &self.bloom_down_groups[usize::from(self.direct)];
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("bloom"),
            timestamp_writes: crate::timing::compute("bloom"),
        });
        let groups = |size: [u32; 2]| (size[0].div_ceil(8), size[1].div_ceil(8));
        pass.set_pipeline(&self.bloom_down_pipeline);
        for (i, group) in down.iter().enumerate() {
            pass.set_bind_group(0, group, &[(i * stride) as u32]);
            let (x, y) = groups(self.bloom_mips[i].1);
            pass.dispatch_workgroups(x, y, 1);
        }
        // The upsamples, smallest first, each adding into the level above it.
        pass.set_pipeline(&self.bloom_up_pipeline);
        for i in (1..BLOOM_LEVELS).rev() {
            pass.set_bind_group(0, &self.bloom_up_groups[i - 1], &[(i * stride) as u32]);
            let (x, y) = groups(self.bloom_mips[i - 1].1);
            pass.dispatch_workgroups(x, y, 1);
        }
    }
}
