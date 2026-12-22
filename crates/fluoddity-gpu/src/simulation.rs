//! The simulation: Fluoddity-Web's `particleSystem/particleSystem.ts`,
//! the studio's part (every particle alive, one config slot per cohort; no
//! picking, no painted field, no sand).
//!
//! One sub-step is two passes. `entityUpdate.wgsl` moves every particle
//! (frame 0 resets them) and adds its trail deposit to the splat
//! accumulator with atomics; `canvas.wgsl` decays and diffuses the front
//! canvas into the back one, adds and clears the accumulator, and the two
//! swap. Each sub-step's uniforms sit in their own 256-byte slice, all
//! written before the encoder is recorded, bound by dynamic offset.

use fluoddity_core::config::{Boundary, SimulationConfig, WorldConfig, WorldSettings};
use fluoddity_core::layout::Layout;
use fluoddity_core::pack;
use fluoddity_core::slots::config_slots;

use crate::shaders;

/// The canvas's texel format: half floats (velocity in r and g),
/// filterable without device features. Ours: four channels where upstream
/// has two (`rg16float`), because the canvas update is a compute pass
/// writing it as a storage texture and `rgba16float` is the portable half
/// float storage format; r and g round as before, b and a stay 0.
pub const CANVAS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// The painted field's format, for its 1×1 stand-in (`FIELD_FORMAT`).
const FIELD_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Texels a side of the canvas update's workgroups (`canvas.wgsl`).
const CANVAS_WORKGROUP: u32 = 8;
/// Entities per workgroup of the entity update (`WORKGROUP_SIZE`).
const WORKGROUP_SIZE: u32 = 256;
/// Config slots per workgroup of the rule bake.
const RULES_WORKGROUP_SIZE: u32 = 64;
/// The free list's size in the studio: a header and one slot, bound
/// because the shader declares it, never read (`freeListSize(0)`).
const FREE_LIST_DUMMY_SIZE: u64 = 16;
/// The pipeline constant every shader that indexes the config buffer
/// takes: one slot per cohort.
const PER_COHORT: &[(&str, f64)] = &[("CONFIG_PER_COHORT", 1.0)];
/// Sub-step counts wrap below this, skipping 0 (the reset sentinel). The
/// shaders hash `f32(frame)` and `f32(frame) + 0.25` (the deposit's draw):
/// above 2²² a float steps by 0.5, the quarter rounds away and the deposit
/// draws what the sensor jitter draws. A screensaver may run that long (four
/// hours at 300 steps a second); a browser tab rarely did.
const FRAME_WRAP: i32 = 1 << 22;

/// A canvas texture.
#[derive(Debug)]
struct Canvas {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

/// The simulation of one world.
#[derive(Debug)]
pub struct Simulation {
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// Canvas texels.
    canvas_size: [u32; 2],
    /// Particles.
    entity_count: u32,
    /// √(world size), which scales every distance and force.
    sqrt_world_size: f64,
    /// The population (the preset's first config); with several species,
    /// the first's.
    config: SimulationConfig,
    /// The world's species and the copies of each cohort's slot each gets
    /// (`slots::world_slots`); one, with one copy, for a preset.
    species: Vec<(SimulationConfig, usize)>,
    /// The slots uploaded, before the bake (the display colours by them).
    slots: Vec<SimulationConfig>,
    /// Ours: cell types (one: upstream's world).
    cell_types: fluoddity_core::celltypes::CellTypes,
    /// Each slot's cohort within its species, for the bake.
    cohort_of: wgpu::Buffer,
    /// Ours: rebirth of an index range (`respawn.wgsl`), for evolution.
    respawn_pipeline: wgpu::ComputePipeline,
    respawn_layout: wgpu::BindGroupLayout,
    respawn_uniforms: wgpu::Buffer,
    /// The world settings.
    world: WorldSettings,
    /// How grid starts are laid out.
    layout: Layout,
    /// Each cohort's home on the honeycomb (`homes` in the shader).
    homes: wgpu::Buffer,
    /// The honeycomb's fence radius: half its spacing.
    fence_radius: f32,
    /// Slots in the config buffer (cohorts).
    slot_count: u32,
    /// Sub-steps run; 0 makes the next one a reset.
    frame: i32,
    /// The config buffer holds parent rules the bake has not mutated yet.
    rules_dirty: bool,

    entities: wgpu::Buffer,
    configs: wgpu::Buffer,
    splat: wgpu::Buffer,
    free_list: wgpu::Buffer,
    canvases: [Canvas; 2],
    /// Which canvas is the front (read, and shown).
    front: usize,
    /// The painted field's stand-in, also the camera field's.
    _dummy_field: wgpu::Texture,

    entity_uniforms: wgpu::Buffer,
    canvas_uniforms: wgpu::Buffer,
    entity_stride: u64,
    canvas_stride: u64,
    /// Sub-steps the two uniform buffers have slices for.
    uniform_slots: u32,

    entity_pipeline: wgpu::ComputePipeline,
    canvas_pipeline: wgpu::ComputePipeline,
    rules_pipeline: wgpu::ComputePipeline,
    entity_state_layout: wgpu::BindGroupLayout,
    canvas_uniform_layout: wgpu::BindGroupLayout,
    rules_layout: wgpu::BindGroupLayout,
    entity_state: wgpu::BindGroup,
    canvas_state: wgpu::BindGroup,
    rules_group: wgpu::BindGroup,
    /// Texture groups, `[wrap][front]`: samplers are immutable, so the
    /// boundary mode picks a prebuilt group (repeat or clamp).
    entity_textures: [[wgpu::BindGroup; 2]; 2],
    canvas_textures: [[wgpu::BindGroup; 2]; 2],
}

/// A storage buffer binding.
fn storage(
    binding: u32,
    visibility: wgpu::ShaderStages,
    read_only: bool,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

/// A uniform buffer binding of `size` bytes at a dynamic offset.
fn dynamic_uniform(
    binding: u32,
    visibility: wgpu::ShaderStages,
    size: usize,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: true,
            min_binding_size: wgpu::BufferSize::new(size as u64),
        },
        count: None,
    }
}

/// A filterable float texture binding.
pub(crate) fn texture(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

/// A filtering sampler binding.
pub(crate) fn sampler(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    }
}

/// `size` rounded up to a multiple of `align`.
fn align_to(size: usize, align: u32) -> u64 {
    (size as u64).div_ceil(u64::from(align)) * u64::from(align)
}

impl Simulation {
    /// A world of `canvas_size` texels and `entity_count` particles running
    /// `config` in `world`, reset (the first sub-step lays the particles
    /// out). √(world size) follows from the entity count, as upstream's
    /// studio derives it.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        config: &SimulationConfig,
        world: WorldSettings,
        canvas_size: [u32; 2],
        entity_count: u32,
    ) -> Simulation {
        let compute = wgpu::ShaderStages::COMPUTE;
        let sqrt_world_size = fluoddity_core::sizing::sqrt_world_size(entity_count);

        // Sized exactly: the shader's bounds check and its cohort division
        // use `arrayLength(&entities)`.
        let entities = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("entities"),
            size: u64::from(entity_count) * pack::ENTITY_SIZE as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let slots = config_slots(config);
        let configs = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("configs"),
            size: (slots.len() * pack::CONFIG_DATA_SIZE) as u64,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        // One (x, y) i32 pair per texel; created zeroed, which is the empty
        // accumulator the first step expects.
        let splat = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("splat accumulator"),
            size: u64::from(canvas_size[0]) * u64::from(canvas_size[1]) * 8,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let free_list = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("free list (unused)"),
            size: FREE_LIST_DUMMY_SIZE,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let make_canvas = |label| {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: canvas_size[0],
                    height: canvas_size[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: CANVAS_FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::STORAGE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            Canvas { texture, view }
        };
        let canvases = [make_canvas("canvas a"), make_canvas("canvas b")];
        let dummy_field = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("field stand-in"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FIELD_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let dummy_view = dummy_field.create_view(&wgpu::TextureViewDescriptor::default());
        let make_sampler = |label, mode| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some(label),
                address_mode_u: mode,
                address_mode_v: mode,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            })
        };
        // [clamp, repeat], indexed by "the boundary wraps".
        let samplers = [
            make_sampler("canvas clamp", wgpu::AddressMode::ClampToEdge),
            make_sampler("canvas repeat", wgpu::AddressMode::Repeat),
        ];

        let align = device.limits().min_uniform_buffer_offset_alignment;
        let entity_stride = align_to(pack::ENTITY_UPDATE_UNIFORM_SIZE, align);
        let canvas_stride = align_to(pack::CANVAS_UNIFORM_SIZE, align);
        let uniform_slots = 1;
        let entity_uniforms = uniform_buffer(
            device,
            "entity update uniforms",
            entity_stride,
            uniform_slots,
        );
        let canvas_uniforms =
            uniform_buffer(device, "canvas uniforms", canvas_stride, uniform_slots);

        // The entity update.
        let entity_state_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("entity update state"),
                entries: &[
                    storage(0, compute, false),
                    storage(1, compute, true),
                    dynamic_uniform(2, compute, pack::ENTITY_UPDATE_UNIFORM_SIZE),
                    storage(3, compute, false),
                    storage(4, compute, false),
                    // fluoddity-scr: the honeycomb's homes.
                    storage(5, compute, true),
                ],
            });
        let entity_texture_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("entity update textures"),
                entries: &[
                    texture(0, compute),
                    sampler(1, compute),
                    texture(2, compute),
                    sampler(3, compute),
                    texture(4, compute),
                ],
            });
        let module = shader(device, "entityUpdate", shaders::ENTITY_UPDATE);
        let entity_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("entity update"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("entity update"),
                    bind_group_layouts: &[Some(&entity_state_layout), Some(&entity_texture_layout)],
                    immediate_size: 0,
                }),
            ),
            module: &module,
            entry_point: Some("main"),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: PER_COHORT,
                ..Default::default()
            },
            cache: None,
        });

        // The canvas pass.
        let canvas_uniform_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("canvas state"),
                entries: &[
                    dynamic_uniform(0, compute, pack::CANVAS_UNIFORM_SIZE),
                    storage(1, compute, false),
                ],
            });
        let canvas_texture_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("canvas textures"),
                entries: &[
                    texture(0, compute),
                    sampler(1, compute),
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: compute,
                        ty: wgpu::BindingType::StorageTexture {
                            access: wgpu::StorageTextureAccess::WriteOnly,
                            format: CANVAS_FORMAT,
                            view_dimension: wgpu::TextureViewDimension::D2,
                        },
                        count: None,
                    },
                ],
            });
        let module = shader(device, "canvas", shaders::CANVAS);
        let canvas_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("canvas update"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("canvas update"),
                    bind_group_layouts: &[
                        Some(&canvas_uniform_layout),
                        Some(&canvas_texture_layout),
                    ],
                    immediate_size: 0,
                }),
            ),
            module: &module,
            entry_point: Some("cs_main"),
            compilation_options: Default::default(),
            cache: None,
        });

        // The rule bake.
        let rules_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("cohort rules"),
            entries: &[storage(0, compute, false), storage(1, compute, true)],
        });
        let module = shader(device, "cohortRules", shaders::COHORT_RULES);
        let rules_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("cohort rules"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("cohort rules"),
                    bind_group_layouts: &[Some(&rules_layout)],
                    immediate_size: 0,
                }),
            ),
            module: &module,
            entry_point: Some("main"),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: PER_COHORT,
                ..Default::default()
            },
            cache: None,
        });

        // The texture groups: [clamp, repeat] × [a front, b front]. The
        // painted field shares the canvas's sampler, as upstream binds it.
        let entity_textures = [0, 1].map(|wrap| {
            [0, 1].map(|front| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("entity update textures"),
                    layout: &entity_texture_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&canvases[front].view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&samplers[wrap]),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(&dummy_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::Sampler(&samplers[wrap]),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: wgpu::BindingResource::TextureView(&dummy_view),
                        },
                    ],
                })
            })
        });
        let canvas_textures = [0, 1].map(|wrap| {
            [0, 1].map(|front| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("canvas textures"),
                    layout: &canvas_texture_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&canvases[front].view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&samplers[wrap]),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(&canvases[1 - front].view),
                        },
                    ],
                })
            })
        });

        // One placeholder home; `upload_configs` writes the real table.
        let homes = homes_buffer(device, 1);
        let cohort_of = cohort_buffer(device, slots.len());
        let (entity_state, canvas_state, rules_group) = state_groups(
            device,
            [&entity_state_layout, &canvas_uniform_layout, &rules_layout],
            [
                &entities,
                &configs,
                &entity_uniforms,
                &free_list,
                &splat,
                &canvas_uniforms,
                &homes,
                &cohort_of,
            ],
        );
        // Ours: the respawn pass.
        let respawn_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("respawn"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: compute,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                storage(1, compute, false),
            ],
        });
        let module = shader(device, "respawn", shaders::RESPAWN);
        let respawn_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("respawn"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("respawn"),
                    bind_group_layouts: &[Some(&respawn_layout)],
                    immediate_size: 0,
                }),
            ),
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let respawn_uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("respawn uniforms"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let mut simulation = Simulation {
            device: device.clone(),
            queue: queue.clone(),
            canvas_size,
            entity_count,
            sqrt_world_size,
            config: config.clone(),
            species: vec![(config.clone(), 1)],
            slots: slots.clone(),
            cell_types: fluoddity_core::celltypes::CellTypes::default(),
            cohort_of,
            respawn_pipeline,
            respawn_layout,
            respawn_uniforms,
            world,
            layout: Layout::default(),
            homes,
            fence_radius: 0.0,
            slot_count: slots.len() as u32,
            frame: 0,
            rules_dirty: false,
            entities,
            configs,
            splat,
            free_list,
            canvases,
            front: 0,
            _dummy_field: dummy_field,
            entity_uniforms,
            canvas_uniforms,
            entity_stride,
            canvas_stride,
            uniform_slots,
            entity_pipeline,
            canvas_pipeline,
            rules_pipeline,
            entity_state_layout,
            canvas_uniform_layout,
            rules_layout,
            entity_state,
            canvas_state,
            rules_group,
            entity_textures,
            canvas_textures,
        };
        simulation.upload_configs();
        simulation
    }

    /// Run `config` in `world` from now on, and reset.
    pub fn set_preset(&mut self, config: &SimulationConfig, world: WorldSettings) {
        self.set_species(&[(config.clone(), 1)], world);
    }

    /// Run several species in `world` from now on, and reset: each a
    /// config and the copies of its cohorts' slots it fills (its share of
    /// the particles; `slots::even_copies`). The first leads: it is
    /// [`Simulation::config`].
    ///
    /// # Panics
    /// With no species.
    pub fn set_species(&mut self, species: &[(SimulationConfig, usize)], world: WorldSettings) {
        assert!(!species.is_empty(), "a world needs a species");
        self.config = species[0].0.clone();
        self.species = species.to_vec();
        self.world = world;
        self.upload_configs();
        self.reset();
    }

    /// The world settings.
    pub fn world(&self) -> WorldSettings {
        self.world
    }

    /// The slots of the config buffer, before the bake: one per cohort
    /// (and copy) of each species, times the cell types.
    pub fn slots(&self) -> &[SimulationConfig] {
        &self.slots
    }

    /// Cell types from the next reset (`fluoddity_core::celltypes`); one
    /// type: upstream's world. Restarts the world.
    pub fn set_cell_types(&mut self, types: fluoddity_core::celltypes::CellTypes) {
        self.cell_types = types;
        self.upload_configs();
        self.reset();
    }

    /// The cell types in use.
    pub fn cell_types(&self) -> fluoddity_core::celltypes::CellTypes {
        self.cell_types
    }

    /// Lineages: the cohorts, one per slot without cell types, one per
    /// `types` slots with them (a lineage's tissues).
    pub fn lineages(&self) -> usize {
        (self.slot_count / self.cell_types.count()).max(1) as usize
    }

    /// The particles of lineage `i`: their index range (a cohort's
    /// particles are a fixed share of the buffer, `get_cohort`, whatever
    /// its cell types).
    pub fn slot_range(&self, i: usize) -> std::ops::Range<u32> {
        let n = u64::from(self.entity_count);
        let lineages = self.lineages() as u64;
        let at = |k: u64| ((k * n).div_ceil(lineages)) as u32;
        at(i as u64)..at(i as u64 + 1)
    }

    /// The slots as the GPU holds them now, rules baked (stalls until the
    /// GPU is done). For evolution: a child is bred from a parent's baked
    /// rule.
    pub fn read_configs(&self) -> anyhow::Result<Vec<SimulationConfig>> {
        let size = self.configs.size();
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("configs readback"),
            size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&self.configs, 0, &staging, 0, size);
        self.queue.submit([encoder.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        staging.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| anyhow::anyhow!("waiting for the GPU: {e}"))?;
        rx.recv()
            .map_err(|_| anyhow::anyhow!("map callback never ran"))?
            .map_err(|e| anyhow::anyhow!("mapping the configs: {e}"))?;
        let configs = {
            let data = staging
                .slice(..)
                .get_mapped_range()
                .map_err(|e| anyhow::anyhow!("reading the configs: {e}"))?;
            data.as_chunks::<{ pack::CONFIG_DATA_SIZE }>()
                .0
                .iter()
                .map(|r| pack::read_config_record(r))
                .collect()
        };
        staging.unmap();
        Ok(configs)
    }

    /// The baked slots (each cohort's mutation in its rule) a world of
    /// `species` would have, read back without touching the particles: its
    /// slots uploaded and baked, read, then the playing species' slots
    /// uploaded again (baked before the next sub-step). For metamorphosis:
    /// the rules a world becomes, slot for slot (`species` must make as
    /// many slots as the playing ones).
    pub fn bake_rules(
        &mut self,
        species: &[(SimulationConfig, usize)],
    ) -> anyhow::Result<Vec<SimulationConfig>> {
        let playing = std::mem::replace(&mut self.species, species.to_vec());
        self.upload_configs();
        let mut encoder = self.device.create_command_encoder(&Default::default());
        self.record_rule_bake(&mut encoder);
        self.queue.submit([encoder.finish()]);
        let baked = self.read_configs();
        self.species = playing;
        self.upload_configs();
        baked
    }

    /// Write slot `i` as `config` is, rule included, with NO bake: the rule
    /// given is the one its particles obey from the next sub-step (for
    /// evolution: a child's rule, mutated on the host from a parent's baked
    /// one). Out of range: nothing.
    pub fn set_slot(&mut self, i: usize, config: &SimulationConfig) {
        if i >= self.slot_count as usize {
            return;
        }
        let mut record = vec![0u8; pack::CONFIG_DATA_SIZE];
        pack::write_config_record(config, &mut record);
        self.queue
            .write_buffer(&self.configs, (i * pack::CONFIG_DATA_SIZE) as u64, &record);
        if let Some(slot) = self.slots.get_mut(i) {
            *slot = config.clone();
        }
    }

    /// Put the particles of lineage `i` back as fresh entities in a disc of
    /// `radius` round `centre` (world units), reproducibly from `seed`,
    /// before the next sub-step (`respawn.wgsl`). For evolution: a lineage
    /// reborn beside its parent.
    pub fn respawn(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        i: usize,
        centre: [f32; 2],
        radius: f32,
        seed: u32,
    ) {
        self.respawn_part(encoder, i, centre, radius, seed, 0.0..1.0);
    }

    /// [`Simulation::respawn`] for the share `part` (0..1) of lineage `i`'s
    /// particles only, so a rebirth can be spread over frames. One call per
    /// submit: the pass's uniforms are written by the queue.
    pub fn respawn_part(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        i: usize,
        centre: [f32; 2],
        radius: f32,
        seed: u32,
        part: std::ops::Range<f32>,
    ) {
        let whole = self.slot_range(i);
        let len = (whole.end - whole.start) as f32;
        let at = |t: f32| whole.start + (t.clamp(0.0, 1.0) * len).round() as u32;
        let range = at(part.start)..at(part.end);
        if range.is_empty() {
            return;
        }
        let size = (0.0015 / self.sqrt_world_size) as f32;
        let mut bytes = Vec::with_capacity(32);
        // Reborn as the lineage's first cell type.
        let slot = i as u32 * self.cell_types.count();
        for v in [range.start, range.end, slot, seed] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        for v in [centre[0], centre[1], radius, size] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        self.queue.write_buffer(&self.respawn_uniforms, 0, &bytes);
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("respawn"),
            layout: &self.respawn_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.respawn_uniforms.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.entities.as_entire_binding(),
                },
            ],
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("respawn"),
            timestamp_writes: crate::timing::compute("respawn"),
        });
        pass.set_pipeline(&self.respawn_pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups((range.end - range.start).div_ceil(256), 1, 1);
    }

    /// Lay grid starts out as `layout` from the next reset (fences follow
    /// it at once).
    pub fn set_layout(&mut self, layout: Layout) {
        self.layout = layout;
        self.upload_homes();
    }

    /// Start over: the next sub-step lays every particle out again and
    /// clears the trails (frame 0 is the sentinel all passes watch).
    pub fn reset(&mut self) {
        self.frame = 0;
    }

    /// Canvas texels.
    pub fn canvas_size(&self) -> [u32; 2] {
        self.canvas_size
    }

    /// Particles.
    pub fn entity_count(&self) -> u32 {
        self.entity_count
    }

    /// The population running.
    pub fn config(&self) -> &SimulationConfig {
        &self.config
    }

    /// Sub-steps run since the last reset (modulo a large wrap).
    pub fn frame(&self) -> i32 {
        self.frame
    }

    /// The entity buffer (for drawing the particles).
    pub fn entities(&self) -> &wgpu::Buffer {
        &self.entities
    }

    /// Every particle's position (world units), read back from the GPU:
    /// waits for the work submitted so far. For measuring, not for frames.
    pub fn read_positions(&self) -> anyhow::Result<Vec<[f32; 2]>> {
        let size = self.entities.size();
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("positions readback"),
            size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&self.entities, 0, &staging, 0, size);
        self.queue.submit([encoder.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        staging.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| anyhow::anyhow!("waiting for the GPU: {e}"))?;
        rx.recv()
            .map_err(|_| anyhow::anyhow!("map callback never ran"))?
            .map_err(|e| anyhow::anyhow!("mapping the entities: {e}"))?;
        let positions = {
            let data = staging
                .slice(..)
                .get_mapped_range()
                .map_err(|e| anyhow::anyhow!("reading the entities: {e}"))?;
            // An entity is pos_vel then misc, 8 floats: the position is the
            // first two.
            data.as_chunks::<{ pack::ENTITY_SIZE }>()
                .0
                .iter()
                .map(|e| {
                    let f = |i: usize| f32::from_le_bytes([e[i], e[i + 1], e[i + 2], e[i + 3]]);
                    [f(0), f(4)]
                })
                .collect()
        };
        staging.unmap();
        Ok(positions)
    }

    /// The front canvas: the trails after the last sub-step.
    pub fn canvas(&self) -> &wgpu::TextureView {
        &self.canvases[self.front].view
    }

    /// The front canvas's texture (for reading back).
    pub fn canvas_texture(&self) -> &wgpu::Texture {
        &self.canvases[self.front].texture
    }

    /// Record `steps` sub-steps into `encoder`, calling `after_step`
    /// after each step `renders_after` names (with its index) so the
    /// display can sample mid-frame (`runFrame`; upstream calls it after
    /// every step). Their uniforms are written first, through the queue.
    pub fn run_frame(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        steps: u32,
        renders_after: impl Fn(u32) -> bool,
        mut after_step: impl FnMut(&mut wgpu::CommandEncoder, &Simulation, u32),
    ) {
        let steps = steps.max(1);
        self.ensure_uniform_capacity(steps);
        let world = WorldConfig {
            settings: self.world,
            sqrt_world_size: self.sqrt_world_size,
            config_count: self.slot_count as i32,
            cell_types: self.cell_types,
        };
        let mut entity_bytes = vec![0; self.entity_stride as usize * steps as usize];
        let mut canvas_bytes = vec![0; self.canvas_stride as usize * steps as usize];
        let mut frame = self.frame;
        for i in 0..steps as usize {
            let e = pack::pack_entity_update_uniforms(
                &world,
                self.canvas_size,
                frame,
                self.layout,
                self.fence_radius,
            );
            let at = i * self.entity_stride as usize;
            entity_bytes[at..at + e.len()].copy_from_slice(&e);
            let c = pack::pack_canvas_uniforms(&world, frame);
            let at = i * self.canvas_stride as usize;
            canvas_bytes[at..at + c.len()].copy_from_slice(&c);
            frame = if frame + 1 >= FRAME_WRAP {
                1
            } else {
                frame + 1
            };
        }
        self.queue
            .write_buffer(&self.entity_uniforms, 0, &entity_bytes);
        self.queue
            .write_buffer(&self.canvas_uniforms, 0, &canvas_bytes);

        self.record_rule_bake(encoder);
        // Ours: the sub-steps between renders run in ONE compute pass, each
        // an entity dispatch then a canvas dispatch (every dispatch is its
        // own usage scope, so each sees the last one's writes).
        let mut i = 0;
        while i < steps {
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("sub-steps"),
                    timestamp_writes: crate::timing::compute("sub-steps"),
                });
                loop {
                    self.update_entities(&mut pass, i);
                    self.update_canvas(&mut pass, i);
                    i += 1;
                    if i == steps || renders_after(i - 1) {
                        break;
                    }
                }
            }
            if renders_after(i - 1) {
                after_step(encoder, self, i - 1);
            }
        }
        self.frame = frame;
    }

    /// Write the slots and schedule the bake (`uploadConfigs`): the only
    /// writer of the config buffer.
    fn upload_configs(&mut self) {
        let species: Vec<(&SimulationConfig, usize)> =
            self.species.iter().map(|(c, n)| (c, *n)).collect();
        let (slots, cohort_of) = fluoddity_core::slots::world_slots(&species);
        let (slots, cohort_of) =
            fluoddity_core::celltypes::expand(&slots, &cohort_of, &self.cell_types);
        let bytes = pack::pack_configs(&slots);
        let mut rebuild = false;
        if bytes.len() as u64 != self.configs.size() {
            self.configs = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("configs"),
                size: bytes.len() as u64,
                usage: wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_DST
                    | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            rebuild = true;
        }
        if (cohort_of.len() * 8) as u64 != self.cohort_of.size() {
            self.cohort_of = cohort_buffer(&self.device, cohort_of.len());
            rebuild = true;
        }
        if rebuild {
            self.rebuild_state_groups();
        }
        self.slot_count = slots.len() as u32;
        // Lands before the next submit's passes, as upstream's writeBuffer.
        self.queue.write_buffer(&self.configs, 0, &bytes);
        // Each slot's cohort and whether it mutates the retired way.
        let cohorts: Vec<u8> = cohort_of
            .iter()
            .zip(&slots)
            .flat_map(|(c, s)| [*c, f32::from(u8::from(s.mutation_v1))])
            .flat_map(f32::to_le_bytes)
            .collect();
        self.queue.write_buffer(&self.cohort_of, 0, &cohorts);
        self.slots = slots;
        self.rules_dirty = true;
        self.upload_homes();
    }

    /// Write each cohort's home on the honeycomb, for the preset's cohorts
    /// and this world (one entry, unused, under the grid).
    fn upload_homes(&mut self) {
        // One home per cohort, not per slot: a cohort's cell types share it.
        let comb = fluoddity_core::layout::honeycomb(
            (self.slot_count / self.cell_types.count()).max(1) as usize,
            fluoddity_core::sizing::world_half_extent(self.canvas_size).map(|e| e as f32),
        );
        self.fence_radius = comb.spacing / 2.0;
        let bytes: Vec<u8> = comb
            .homes
            .iter()
            .flat_map(|h| h.iter().flat_map(|c| c.to_le_bytes()))
            .collect();
        if bytes.len() as u64 != self.homes.size() {
            self.homes = homes_buffer(&self.device, comb.homes.len());
            self.rebuild_state_groups();
        }
        self.queue.write_buffer(&self.homes, 0, &bytes);
    }

    /// Bake each slot's cohort mutation into its rule, once per upload
    /// (`recordRuleBake`).
    fn record_rule_bake(&mut self, encoder: &mut wgpu::CommandEncoder) {
        if !self.rules_dirty {
            return;
        }
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("cohort rules"),
            timestamp_writes: crate::timing::compute("cohort rules"),
        });
        pass.set_pipeline(&self.rules_pipeline);
        pass.set_bind_group(0, &self.rules_group, &[]);
        pass.dispatch_workgroups(self.slot_count.div_ceil(RULES_WORKGROUP_SIZE), 1, 1);
        drop(pass);
        self.rules_dirty = false;
    }

    /// Grow the per-sub-step uniform buffers for `steps` slices
    /// (`ensureUniformCapacity`; never shrinks).
    fn ensure_uniform_capacity(&mut self, steps: u32) {
        if steps <= self.uniform_slots {
            return;
        }
        self.uniform_slots = steps;
        self.entity_uniforms = uniform_buffer(
            &self.device,
            "entity update uniforms",
            self.entity_stride,
            steps,
        );
        self.canvas_uniforms =
            uniform_buffer(&self.device, "canvas uniforms", self.canvas_stride, steps);
        self.rebuild_state_groups();
    }

    /// The bind groups that hold the config and uniform buffers.
    fn rebuild_state_groups(&mut self) {
        (self.entity_state, self.canvas_state, self.rules_group) = state_groups(
            &self.device,
            [
                &self.entity_state_layout,
                &self.canvas_uniform_layout,
                &self.rules_layout,
            ],
            [
                &self.entities,
                &self.configs,
                &self.entity_uniforms,
                &self.free_list,
                &self.splat,
                &self.canvas_uniforms,
                &self.homes,
                &self.cohort_of,
            ],
        );
    }

    /// `[wrap][front]` index of the texture groups.
    fn texture_group(&self) -> (usize, usize) {
        (
            usize::from(self.world.boundary == Boundary::Wrap),
            self.front,
        )
    }

    fn update_entities(&self, pass: &mut wgpu::ComputePass<'_>, slot: u32) {
        let (wrap, front) = self.texture_group();
        pass.set_pipeline(&self.entity_pipeline);
        pass.set_bind_group(0, &self.entity_state, &[slot * self.entity_stride as u32]);
        pass.set_bind_group(1, &self.entity_textures[wrap][front], &[]);
        pass.dispatch_workgroups(self.entity_count.div_ceil(WORKGROUP_SIZE), 1, 1);
    }

    fn update_canvas(&mut self, pass: &mut wgpu::ComputePass<'_>, slot: u32) {
        let (wrap, front) = self.texture_group();
        pass.set_pipeline(&self.canvas_pipeline);
        pass.set_bind_group(0, &self.canvas_state, &[slot * self.canvas_stride as u32]);
        pass.set_bind_group(1, &self.canvas_textures[wrap][front], &[]);
        pass.dispatch_workgroups(
            self.canvas_size[0].div_ceil(CANVAS_WORKGROUP),
            self.canvas_size[1].div_ceil(CANVAS_WORKGROUP),
            1,
        );
        // The swap: what this pass wrote is what the next step senses.
        self.front = 1 - front;
    }
}

/// A storage buffer for `count` slots' cohorts and retired-mutation flags
/// (two floats each).
fn cohort_buffer(device: &wgpu::Device, count: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("cohort of each slot"),
        size: (count.max(1) * 8) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// A storage buffer for `count` homes (two floats each).
fn homes_buffer(device: &wgpu::Device, count: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("honeycomb homes"),
        size: (count.max(1) * 8) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// A uniform buffer of `slots` slices of `stride` bytes.
fn uniform_buffer(device: &wgpu::Device, label: &str, stride: u64, slots: u32) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: stride * u64::from(slots),
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// The entity update's, the canvas pass's and the bake's state groups,
/// from their layouts and [entities, configs, entity uniforms, free list,
/// splat, canvas uniforms, homes, cohort of each slot].
fn state_groups(
    device: &wgpu::Device,
    [entity_layout, canvas_layout, rules_layout]: [&wgpu::BindGroupLayout; 3],
    [
        entities,
        configs,
        entity_uniforms,
        free_list,
        splat,
        canvas_uniforms,
        homes,
        cohort_of,
    ]: [&wgpu::Buffer; 8],
) -> (wgpu::BindGroup, wgpu::BindGroup, wgpu::BindGroup) {
    fn whole(binding: u32, buffer: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
        wgpu::BindGroupEntry {
            binding,
            resource: buffer.as_entire_binding(),
        }
    }
    fn slice(binding: u32, buffer: &wgpu::Buffer, size: usize) -> wgpu::BindGroupEntry<'_> {
        wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer,
                offset: 0,
                size: wgpu::BufferSize::new(size as u64),
            }),
        }
    }
    let entity = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("entity update state"),
        layout: entity_layout,
        entries: &[
            whole(0, entities),
            whole(1, configs),
            slice(2, entity_uniforms, pack::ENTITY_UPDATE_UNIFORM_SIZE),
            whole(3, free_list),
            whole(4, splat),
            whole(5, homes),
        ],
    });
    let canvas = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("canvas state"),
        layout: canvas_layout,
        entries: &[
            slice(0, canvas_uniforms, pack::CANVAS_UNIFORM_SIZE),
            whole(1, splat),
        ],
    });
    let rules = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("cohort rules"),
        layout: rules_layout,
        entries: &[whole(0, configs), whole(1, cohort_of)],
    });
    (entity, canvas, rules)
}

/// A shader module from resolved WGSL.
pub(crate) fn shader(device: &wgpu::Device, label: &str, source: &str) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Gpu;

    /// Slots read back are the slots written, their rules baked; a slot
    /// written with `set_slot` reads back as given (no bake); its particles
    /// are reborn where asked. Skipped without a GPU.
    #[test]
    fn slots_round_trip_and_respawn() {
        let Ok(gpu) = Gpu::headless() else {
            eprintln!("no GPU: skipped");
            return;
        };
        let preset = fluoddity_core::preset::find("Orchids").unwrap();
        let desk = fluoddity_core::desk::Desk::new(
            vec![fluoddity_core::desk::Rect::new(0.0, 0.0, 320.0, 180.0)],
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
        let run =
            |simulation: &mut Simulation,
             frames: u32,
             before: &mut dyn FnMut(&mut wgpu::CommandEncoder, &Simulation)| {
                for _ in 0..frames {
                    let mut encoder = gpu.device.create_command_encoder(&Default::default());
                    before(&mut encoder, simulation);
                    simulation.run_frame(&mut encoder, 2, |_| false, |_, _, _| {});
                    gpu.queue.submit([encoder.finish()]);
                }
            };
        run(&mut simulation, 3, &mut |_, _| {});
        let baked = simulation.read_configs().unwrap();
        let n = simulation.slots().len();
        assert_eq!(baked.len(), n);
        assert!(n >= 8, "Orchids has many cohorts");
        // Baked: every slot's rule differs from the parent's (mutated per
        // cohort), the physics is the parent's.
        let parent = &preset.saved.configs[0];
        for (i, b) in baked.iter().enumerate() {
            assert_ne!(b.rule, parent.rule, "slot {i} not baked");
            assert_eq!(b.drag, parent.drag);
            assert_eq!(b.cohorts, parent.cohorts);
        }
        // A child: slot 3 gets slot 0's baked rule, nudged; it reads back as
        // written, and the others keep theirs (no re-bake).
        let mut child = baked[0].clone();
        child.rule[5] += 0.25;
        simulation.set_slot(3, &child);
        run(&mut simulation, 2, &mut |_, _| {});
        let again = simulation.read_configs().unwrap();
        assert_eq!(again[3].rule, child.rule);
        assert_eq!(again[0].rule, baked[0].rule);
        assert_eq!(again[n - 1].rule, baked[n - 1].rule);
        // Rebirth: slot 3's particles land in a small disc round a point.
        let range = simulation.slot_range(3);
        assert!(range.end > range.start);
        assert_eq!(simulation.slot_range(n - 1).end, desk.entities);
        let centre = [0.6f32, -0.3];
        let mut once = true;
        run(&mut simulation, 1, &mut |encoder, s| {
            if once {
                s.respawn(encoder, 3, centre, 0.05, 7);
                once = false;
            }
        });
        let positions = simulation.read_positions().unwrap();
        let far = positions[range.start as usize..range.end as usize]
            .iter()
            .filter(|p| (p[0] - centre[0]).hypot(p[1] - centre[1]) > 0.08)
            .count();
        assert!(
            far * 100 < range.len(),
            "{far} of {} far from the centre",
            range.len()
        );
        // Another slot was not touched by the rebirth.
        let other = simulation.slot_range(0);
        let near = positions[other.start as usize..other.end as usize]
            .iter()
            .filter(|p| (p[0] - centre[0]).hypot(p[1] - centre[1]) < 0.08)
            .count();
        assert!(
            near * 10 < other.len(),
            "{near} of {} near the centre",
            other.len()
        );
    }
}
