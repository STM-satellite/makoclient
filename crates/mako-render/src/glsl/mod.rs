//! Runs OptiFine shader packs that `mako-shaderpack` translated.
//!
//! The pack's `gbuffers_*` programs draw Mako's own vertices into the `colortex` textures; what a pack has no
//! program for is drawn as always, to `colortex0`. A frame is `shadow`, `shadowcomp`, `prepare`, the solid world,
//! `deferred`, the translucent world and the hand, `composite` and `final`. The bind groups here have nothing in
//! common with those of WGSL packs, which `shader_pipeline.rs` runs.

mod mipmaps;
mod targets;
mod uniforms;
mod wgsl;

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::num::NonZeroU64;
use std::sync::Arc;

use crate::atlas::{FLAT_NORMAL, NO_SPECULAR};
use crate::shader_pack::{GlslPack, ProgramSet};
use glam::{Mat4, Vec3};
use mako_shaderpack::expr::CustomUniforms;
use mako_shaderpack::layout::{
    CustomTexture, DEPTHTEX_COUNT, DEPTHTEX0_BINDING, FRAGMENT_ENTRY, GLOBALS_BINDING,
    GLOBALS_GROUP, GLOBALS_SIZE, LIGHTMAP_BINDING, LINEAR_SAMPLER_BINDING, MakoPackGlobals,
    NEAREST_SAMPLER_BINDING, NOISE_RESOLUTIONS, NOISETEX_BINDING, NORMALS_BINDING, PackProperties,
    SHADOW_CMP_SAMPLER_BINDING, SHADOWCOLOR_COUNT, SHADOWCOLOR0_BINDING, SHADOWTEX_COUNT,
    SHADOWTEX0_BINDING, SPECULAR_BINDING, ShadowConfig, TEXTURE_BINDING, TEXTURES_GROUP,
    VERTEX_ENTRY, colortex_binding, vertex,
};
use mako_shaderpack::{BlockIds, CompiledProgram, Program};

use crate::boxes::BoxRenderer;
use crate::clouds::{CLOUD_VERTICES, CloudRenderer, PackClouds};
use crate::crack::{CRACK_BIAS, CRACK_BLEND, CRACK_PACK_VERTICES, CrackRenderer};
use crate::daylight::Lighting;
use crate::entities::{ENTITY_PACK_VERTICES, ENTITY_VERTICES, EntityRenderer, PackEntities};
use crate::gpu_timing::{GpuTimer, Readback, Section};
use crate::lightmap::Lightmap;
use crate::outline::OutlineRenderer;
use crate::particles::{
    ATLAS, LAYERS, PARTICLE_ALPHA_TEST, PARTICLE_INSTANCES, PackParticles, ParticleRenderer,
};
use crate::queue_gate::GatedQueue;
use crate::screen_overlay::ScreenOverlay;
use crate::shadow_pass::{SHADOW_DEPTH_FORMAT, ShadowMap, ShadowSetup, compare_sampler};
use crate::shadows::ShadowRenderer;
use crate::sky::{SKY_VERTICES, SkyPart, SkyRenderer};
use crate::tiles::{TILE_NORMALS, TILE_VERTICES, TileRenderer};
use crate::v774::EntitiesV774;
use crate::vertex::PackedVertex;
use crate::water_overlay::WaterOverlay;
use crate::weather::{STREAK_INSTANCES, WeatherRenderer};
use crate::world_renderer::{EntityTable, PackTerrain, SECTION_ID_LAYOUT, WorldRenderer};

use mipmaps::{MipDirty, Mipmaps};
use targets::{
    Buffer, COLORS, DEPTH_FORMAT, Fronts, Plan, Targets, Turn, Work, attachments, blend_state,
    color_reads, copy, shadow_buffer, texture,
};
pub(crate) use uniforms::GlslFrame;
pub use uniforms::ShaderPlayer;
use uniforms::{History, SLOTS, Slot};
use wgsl::{Adapter, Extras, Light};

/// For `lightmap` and `noisetex`; see `wgsl.rs`. Not part of the layout translated programs know.
const SMOOTH_SAMPLER_BINDING: u32 = 16;
const REPEAT_SAMPLER_BINDING: u32 = 17;
/// These two do not filter, for pictures of the pack.
const PIXEL_REPEAT_SAMPLER_BINDING: u32 = 33;
const PIXEL_SAMPLER_BINDING: u32 = 34;
/// Where the pipelines have the bind group of the renderer whose vertices they draw.
const STOCK_GROUP: u32 = 2;
/// Uniform buffers have to start at multiples of 256.
const GLOBALS_STRIDE: u64 = 2304;
const _: () = assert!(GLOBALS_SIZE <= GLOBALS_STRIDE && GLOBALS_STRIDE.is_multiple_of(256));
const BLOCK_STATES: usize = 1 << 16;
/// The second layer of a face lies on the first one.
const OVERLAY_BIAS: wgpu::DepthBiasState = wgpu::DepthBiasState {
    constant: -1,
    slope_scale: -1.0,
    clamp: 0.0,
};
/// What Minecraft drops of nearly everything it draws.
const ALPHA_TEST: f32 = 0.1;
const OPAQUE: usize = 0;
const CUTOUT: usize = 1;
const TRANSLUCENT: usize = 2;
const SCENE: &[usize] = &[0];

/// Runs `make` and returns what the device had against it, instead of ending the game.
fn catch<T>(device: &wgpu::Device, label: &str, make: impl FnOnce() -> T) -> Result<T, String> {
    let memory = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let made = make();
    let validation = pollster::block_on(validation.pop());
    let internal = pollster::block_on(internal.pop());
    let memory = pollster::block_on(memory.pop());
    match validation.or(internal).or(memory) {
        Some(error) => Err(format!("{label}: {error}")),
        None => Ok(made),
    }
}

/// `mc_Entity` for every block state: the ids of the pack, and where it has none the block's own.
fn entity_table(ids: &BlockIds) -> EntityTable {
    let mut table: Vec<i32> = (0..BLOCK_STATES as i32).collect();
    let mut unknown = Vec::new();
    // First whole blocks, then those with a data value, which are more exact.
    for exact in [false, true] {
        for (name, id) in ids.iter() {
            let path = name.strip_prefix("minecraft:").unwrap_or(name);
            let (block, meta) = match path.split_once(':') {
                Some((block, meta)) => (block, Some(meta)),
                None => (path, None),
            };
            if meta.is_some() != exact {
                continue;
            }
            let meta = meta.map(|meta| meta.parse::<usize>().ok().filter(|meta| *meta < 16));
            let block = mako_world::blocks::block_id(block);
            let (Some(block), Some(metas)) = (
                block,
                match meta {
                    None => Some(0..16),
                    Some(Some(meta)) => Some(meta..meta + 1),
                    Some(None) => None,
                },
            ) else {
                unknown.push(name);
                continue;
            };
            for meta in metas {
                if let Some(entry) = table.get_mut((usize::from(block) << 4) | meta) {
                    *entry = id.wrapping_mul(16) | meta as i32;
                }
            }
        }
    }
    if !unknown.is_empty() {
        log::warn!(
            "block.properties has {} blocks 1.8.9 does not know, such as {}",
            unknown.len(),
            unknown.first().unwrap_or(&"")
        );
    }
    table.into_boxed_slice()
}

/// The stock renderers' own bind group layouts.
pub(crate) struct StockLayouts<'a> {
    pub world: &'a wgpu::BindGroupLayout,
    pub entities: &'a wgpu::BindGroupLayout,
    pub sky: &'a wgpu::BindGroupLayout,
    pub clouds: &'a wgpu::BindGroupLayout,
    pub tiles: &'a wgpu::BindGroupLayout,
    pub weather: &'a wgpu::BindGroupLayout,
    pub particles: &'a wgpu::BindGroupLayout,
    /// `None` if there are no textures for cracks, and so no cracks.
    pub cracks: Option<&'a wgpu::BindGroupLayout>,
}

/// What `texture` can be.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Sources {
    pub atlas: wgpu::TextureView,
    /// `normals` and `specular` along with the atlas, if a resource pack has any.
    pub normals: Option<wgpu::TextureView>,
    pub specular: Option<wgpu::TextureView>,
    pub sheet: wgpu::TextureView,
    pub tiles: wgpu::TextureView,
    pub sun: wgpu::TextureView,
    pub moon: wgpu::TextureView,
    /// Rain and snow.
    pub weather: Option<[wgpu::TextureView; 2]>,
    /// In the order of the particles' layers.
    pub particles: [Option<wgpu::TextureView>; LAYERS],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    White,
    Atlas,
    Sheet,
    Tiles,
    Sun,
    Moon,
    /// The atlas without its mip levels.
    Cracks,
    Rain,
    Snow,
    /// One of the particles' layers.
    Particles(usize),
}

/// When something is drawn, which decides the copies of the buffers it reads and draws to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    ShadowMap,
    /// Before `deferred`.
    Early,
    Late,
}

/// The textures a program reads, and the layout of a bind group with just those. A layout with all there are would
/// need more than what every GPU has, and `shadowtex` is not the same kind of texture for every program.
struct Textures {
    layout: wgpu::BindGroupLayout,
    reads: Vec<u32>,
    /// Those of `reads` that are pictures of the pack: index in [`Images::pictures`].
    pictures: BTreeMap<u32, usize>,
}

impl Textures {
    fn new(device: &wgpu::Device, program: &CompiledProgram) -> Self {
        let visibility = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let depths = DEPTHTEX0_BINDING..DEPTHTEX0_BINDING + DEPTHTEX_COUNT;
        let shadows = SHADOWTEX0_BINDING..SHADOWTEX0_BINDING + SHADOWTEX_COUNT;
        let textures = program.textures.iter().map(|binding| {
            // Depth is read as an unfilterable float, except where the program compares with it.
            let sample_type = if program.comparisons.contains(binding) {
                wgpu::TextureSampleType::Depth
            } else {
                let depth = depths.contains(binding) || shadows.contains(binding);
                let depth = depth && !program.custom_textures.contains_key(binding);
                wgpu::TextureSampleType::Float { filterable: !depth }
            };
            wgpu::BindGroupLayoutEntry {
                binding: *binding,
                visibility,
                ty: wgpu::BindingType::Texture {
                    sample_type,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }
        });
        use wgpu::SamplerBindingType::{Comparison, Filtering, NonFiltering};
        let samplers = [
            (LINEAR_SAMPLER_BINDING, Filtering),
            (NEAREST_SAMPLER_BINDING, NonFiltering),
            (SMOOTH_SAMPLER_BINDING, Filtering),
            (REPEAT_SAMPLER_BINDING, Filtering),
            (PIXEL_REPEAT_SAMPLER_BINDING, Filtering),
            (PIXEL_SAMPLER_BINDING, Filtering),
            (SHADOW_CMP_SAMPLER_BINDING, Comparison),
        ];
        let samplers = samplers.map(|(binding, kind)| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Sampler(kind),
            count: None,
        });
        let entries: Vec<_> = textures.chain(samplers).collect();
        Self {
            layout: device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("glsl pack textures"),
                entries: &entries,
            }),
            reads: program.textures.clone(),
            pictures: program.custom_textures.clone(),
        }
    }
}

fn globals_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("glsl pack globals"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: GLOBALS_BINDING,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: NonZeroU64::new(GLOBALS_SIZE),
            },
            count: None,
        }],
    })
}

struct Samplers {
    /// Keeps the pixels of the atlas sharp, but goes smoothly from one mip level to the next.
    atlas: wgpu::Sampler,
    /// The same, but never reads a smaller mip level.
    full_size: wgpu::Sampler,
    linear: wgpu::Sampler,
    nearest: wgpu::Sampler,
    repeat: wgpu::Sampler,
    pixel_repeat: wgpu::Sampler,
    /// Compares with the shadow map.
    compare: wgpu::Sampler,
}

impl Samplers {
    fn new(device: &wgpu::Device, shadow: &ShadowConfig) -> Self {
        use wgpu::{AddressMode, FilterMode, MipmapFilterMode};
        let limited = |filter, mipmap_filter, address, lod_max_clamp| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("glsl pack"),
                address_mode_u: address,
                address_mode_v: address,
                mag_filter: filter,
                min_filter: filter,
                mipmap_filter,
                lod_max_clamp,
                ..Default::default()
            })
        };
        let every_level = wgpu::SamplerDescriptor::default().lod_max_clamp;
        let make = |filter, mipmap, address| limited(filter, mipmap, address, every_level);
        let (near, far) = (FilterMode::Nearest, MipmapFilterMode::Nearest);
        let edge = AddressMode::ClampToEdge;
        Self {
            atlas: make(near, MipmapFilterMode::Linear, edge),
            full_size: limited(near, far, edge, 0.0),
            linear: make(FilterMode::Linear, MipmapFilterMode::Linear, edge),
            nearest: make(near, far, edge),
            repeat: make(FilterMode::Linear, far, AddressMode::Repeat),
            pixel_repeat: make(near, far, AddressMode::Repeat),
            compare: compare_sampler(device, shadow),
        }
    }
}

/// A `gbuffers_*` program or `shadow`, with everything it needs to draw.
struct Look {
    pipelines: Vec<wgpu::RenderPipeline>,
    /// The `colortex` (or `shadowcolor`) of each attachment.
    buffers: Vec<usize>,
    stage: Stage,
    textures: Textures,
    entities: bool,
    sources: &'static [Source],
    /// One for each of `sources`.
    groups: Vec<wgpu::BindGroup>,
}

/// The layers of the particles.
const PARTICLE_SOURCES: [Source; LAYERS] = [
    Source::Particles(0),
    Source::Particles(1),
    Source::Particles(2),
    Source::Particles(3),
];

/// How to draw one kind of vertices.
#[derive(Clone, Copy)]
struct Shape<'a> {
    extras: Extras,
    stock: &'a wgpu::BindGroupLayout,
    vertices: &'a [Option<wgpu::VertexBufferLayout<'a>>],
    topology: wgpu::PrimitiveTopology,
    cull: bool,
    blend: Option<wgpu::BlendState>,
    depth_write: bool,
    bias: wgpu::DepthBiasState,
    /// Whether to write color and not only depth.
    color: bool,
}

impl<'a> Shape<'a> {
    fn new(
        adapter: Adapter,
        stock: &'a wgpu::BindGroupLayout,
        vertices: &'a [Option<wgpu::VertexBufferLayout<'a>>],
        light: Light,
    ) -> Self {
        Self {
            extras: Extras {
                adapter,
                alpha_test: Some(ALPHA_TEST),
                one_sided: false,
                light,
            },
            stock,
            vertices,
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull: true,
            blend: None,
            depth_write: true,
            bias: Default::default(),
            color: true,
        }
    }

    /// The same for the shadow map. The backs of faces cast shadows as well, so that light does not come in at the
    /// edge of the world.
    fn caster(self) -> Self {
        Self {
            cull: false,
            ..self
        }
    }

    /// Blends with the world and leaves its depth as it is. Seen from both sides.
    fn blended(self, blend: wgpu::BlendState) -> Self {
        Self {
            cull: false,
            blend: Some(blend),
            depth_write: false,
            ..self
        }
    }

    /// For block breaking, the same as Mako's own pipeline.
    fn cracks(self) -> Self {
        Self {
            bias: CRACK_BIAS,
            ..self.blended(CRACK_BLEND)
        }
    }

    /// For rain and snow.
    fn weather(self) -> Self {
        self.blended(wgpu::BlendState::ALPHA_BLENDING)
    }

    fn particles(self) -> Self {
        let mut shape = self.blended(wgpu::BlendState::ALPHA_BLENDING);
        shape.topology = wgpu::PrimitiveTopology::TriangleStrip;
        shape.extras.alpha_test = Some(PARTICLE_ALPHA_TEST);
        shape
    }

    fn depth(&self, program: Program) -> wgpu::DepthStencilState {
        wgpu::DepthStencilState {
            format: if program == Program::Shadow {
                SHADOW_DEPTH_FORMAT
            } else {
                DEPTH_FORMAT
            },
            depth_write_enabled: Some(self.depth_write),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: Default::default(),
            bias: self.bias,
        }
    }
}

struct Builder<'a> {
    device: &'a wgpu::Device,
    globals: &'a wgpu::BindGroupLayout,
    plan: &'a Plan,
    properties: &'a PackProperties,
    pictures: &'a [CustomTexture],
    scene_format: wgpu::TextureFormat,
}

impl Builder<'_> {
    fn module(&self, label: &str, source: String) -> wgpu::ShaderModule {
        self.device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(Cow::Owned(source)),
            })
    }

    fn textures(&self, program: &CompiledProgram) -> Result<Textures, String> {
        catch(self.device, program.program.name(), || {
            Textures::new(self.device, program)
        })
    }

    fn buffer(&self, program: Program, number: usize) -> Option<Buffer> {
        if program.draws_shadow_colors() {
            let color = self.plan.shadow.as_ref()?.colors[number].as_ref()?;
            Some(shadow_buffer(color, self.device.features()))
        } else {
            self.plan.buffers[number]
        }
    }

    /// The attachments of `program`. What it does not write has to have an empty write mask.
    fn attachments(
        &self,
        program: &CompiledProgram,
        blend: Option<wgpu::BlendState>,
        color: bool,
    ) -> Result<Vec<Option<wgpu::ColorTargetState>>, String> {
        let buffers = attachments(program)?;
        let states = buffers.into_iter().enumerate().map(|(at, number)| {
            let buffer = self.buffer(program.program, number)?;
            let blend = blend_state(self.properties, program.program, number, blend);
            let written = program.outputs.iter().any(|out| usize::from(*out) == at);
            Some(wgpu::ColorTargetState {
                format: buffer.format,
                blend: blend.filter(|_| written && buffer.blends),
                write_mask: if written && color {
                    buffer.channels
                } else {
                    wgpu::ColorWrites::empty()
                },
            })
        });
        Ok(states.collect())
    }

    fn gbuffers(
        &self,
        program: &CompiledProgram,
        stage: Stage,
        sources: &'static [Source],
        shapes: &[Shape<'_>],
    ) -> Result<Look, String> {
        let textures = self.textures(program)?;
        let mut pipelines = Vec::with_capacity(shapes.len());
        for shape in shapes {
            pipelines.push(self.shape(program, &textures, shape)?);
        }
        Ok(Look {
            pipelines,
            buffers: attachments(program)?,
            stage,
            textures,
            entities: wgsl::reads_entity(program),
            sources,
            groups: Vec::new(),
        })
    }

    fn shape(
        &self,
        program: &CompiledProgram,
        textures: &Textures,
        shape: &Shape<'_>,
    ) -> Result<wgpu::RenderPipeline, String> {
        let targets = self.attachments(program, shape.blend, shape.color)?;
        self.pipeline(
            (program, textures),
            shape.extras,
            &targets,
            Some(shape),
            wgpu::PrimitiveState {
                topology: shape.topology,
                cull_mode: shape.cull.then_some(wgpu::Face::Back),
                ..Default::default()
            },
        )
    }

    /// A program that draws one triangle over all of `targets`; by default over its own buffers.
    fn fullscreen(
        &self,
        program: &CompiledProgram,
        targets: Option<wgpu::ColorTargetState>,
    ) -> Result<Fullscreen, String> {
        let extras = Extras {
            adapter: Adapter::Fullscreen,
            alpha_test: None,
            one_sided: false,
            light: Light::new(self.properties),
        };
        let targets = match targets {
            Some(target) => vec![Some(target)],
            None => self.attachments(program, None, true)?,
        };
        let textures = self.textures(program)?;
        let read = (program, &textures);
        Ok(Fullscreen {
            pipeline: self.pipeline(read, extras, &targets, None, Default::default())?,
            textures,
            group: None,
        })
    }

    /// All programs of one kind, in the order they run.
    fn fullscreens(
        &self,
        pack: &GlslPack,
        kind: impl Fn(Program) -> bool,
    ) -> Result<Vec<Fullscreen>, String> {
        let programs = targets::programs(pack, kind).into_iter();
        programs
            .map(|program| self.fullscreen(program, None))
            .collect()
    }

    fn pipeline(
        &self,
        (program, textures): (&CompiledProgram, &Textures),
        extras: Extras,
        targets: &[Option<wgpu::ColorTargetState>],
        shape: Option<&Shape<'_>>,
        primitive: wgpu::PrimitiveState,
    ) -> Result<wgpu::RenderPipeline, String> {
        let name = program.program.name();
        let (vertex, fragment) = wgsl::modules(program, self.pictures, extras)
            .map_err(|error| format!("{name}: {error}"))?;
        catch(self.device, name, || {
            let vertex = self.module(name, vertex);
            let fragment = self.module(name, fragment);
            let stock = shape.map(|shape| shape.stock);
            let groups = [Some(self.globals), Some(&textures.layout), stock];
            let used = if stock.is_some() { 3 } else { 2 };
            let layout = self
                .device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("glsl pack"),
                    bind_group_layouts: &groups[..used],
                    immediate_size: 0,
                });
            self.device
                .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(name),
                    layout: Some(&layout),
                    vertex: wgpu::VertexState {
                        module: &vertex,
                        entry_point: Some(VERTEX_ENTRY),
                        compilation_options: Default::default(),
                        buffers: shape.map_or(&[], |shape| shape.vertices),
                    },
                    primitive,
                    depth_stencil: shape.map(|shape| shape.depth(program.program)),
                    multisample: Default::default(),
                    fragment: Some(wgpu::FragmentState {
                        module: &fragment,
                        entry_point: Some(FRAGMENT_ENTRY),
                        compilation_options: Default::default(),
                        targets,
                    }),
                    multiview_mask: None,
                    cache: None,
                })
        })
    }

    fn bridge(&self) -> Result<Bridge, String> {
        catch(self.device, "colortex0", || {
            let entry = |binding| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            };
            let layout = self
                .device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("colortex0 bridge"),
                    entries: &[entry(0), entry(1)],
                });
            let pipeline_layout =
                self.device
                    .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                        label: Some("colortex0 bridge"),
                        bind_group_layouts: &[Some(&layout)],
                        immediate_size: 0,
                    });
            let module = self.module("colortex0 bridge", include_str!("bridge.wgsl").to_owned());
            let make = |entry, format, write_mask| {
                self.device
                    .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                        label: Some("colortex0 bridge"),
                        layout: Some(&pipeline_layout),
                        vertex: wgpu::VertexState {
                            module: &module,
                            entry_point: Some("vs_main"),
                            compilation_options: Default::default(),
                            buffers: &[],
                        },
                        primitive: Default::default(),
                        depth_stencil: None,
                        multisample: Default::default(),
                        fragment: Some(wgpu::FragmentState {
                            module: &module,
                            entry_point: Some(entry),
                            compilation_options: Default::default(),
                            targets: &[Some(wgpu::ColorTargetState {
                                format,
                                blend: None,
                                write_mask,
                            })],
                        }),
                        multiview_mask: None,
                        cache: None,
                    })
            };
            let back = self.plan.buffers[0].filter(|buffer| buffer.format != self.scene_format);
            Bridge {
                show: make("fs_copy", self.scene_format, wgpu::ColorWrites::COLOR),
                back: back.map(|buffer| make("fs_return", buffer.format, buffer.channels)),
                layout,
                show_group: None,
                back_group: None,
                last_group: None,
            }
        })
    }
}

/// See `bridge.wgsl`. Also shows `colortex0` if the pack has no `final`.
struct Bridge {
    layout: wgpu::BindGroupLayout,
    show: wgpu::RenderPipeline,
    back: Option<wgpu::RenderPipeline>,
    show_group: Option<wgpu::BindGroup>,
    back_group: Option<wgpu::BindGroup>,
    last_group: Option<wgpu::BindGroup>,
}

struct Images {
    white: wgpu::TextureView,
    /// Stands in for a `colortex` that is not there or is being drawn to.
    blank: wgpu::TextureView,
    /// Stands in for a `depthtex` or `shadowtex` that is not there: nothing up to the far plane.
    far: wgpu::TextureView,
    noise: Option<wgpu::TextureView>,
    /// Stands in for `normals`: straight up everywhere. `blank` does for `specular`.
    flat: wgpu::TextureView,
    /// The pack's custom textures, in its order.
    pictures: Vec<wgpu::TextureView>,
}

/// Fills all of `view`.
fn write_image(queue: &GatedQueue, view: &wgpu::TextureView, rgba: &[u8]) {
    let size = view.texture().size();
    queue.write_texture(
        view.texture().as_image_copy(),
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size.width * 4),
            rows_per_image: Some(size.height),
        },
        size,
    );
}

/// The same noise in every session, `side` by `side`.
fn noise(side: u32) -> Vec<u8> {
    let mut state = 0x9E37_79B9_u32;
    let texels = side as usize * side as usize;
    let mut out = Vec::with_capacity(texels * 4);
    for _ in 0..texels {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        out.extend_from_slice(&state.wrapping_mul(0x2C1B_3C6D).to_be_bytes());
    }
    out
}

impl Images {
    fn new(device: &wgpu::Device, queue: &GatedQueue, pack: &GlslPack, with_noise: bool) -> Self {
        let rgba = wgpu::TextureFormat::Rgba8Unorm;
        let filled = wgpu::TextureUsages::COPY_DST;
        let make = |label, size| texture(device, label, size, rgba, filled);
        let white = make("white", (1, 1));
        write_image(queue, &white, &[255; 4]);
        let blank = make("blank", (1, 1));
        write_image(queue, &blank, &NO_SPECULAR);
        let flat = make("flat normals", (1, 1));
        write_image(queue, &flat, &FLAT_NORMAL);
        let noise = with_noise.then(|| {
            let side = pack.noise_resolution;
            let side = side.clamp(*NOISE_RESOLUTIONS.start(), *NOISE_RESOLUTIONS.end());
            let view = make("noisetex", (side, side));
            write_image(queue, &view, &noise(side));
            view
        });
        let limit = device.limits().max_texture_dimension_2d;
        let pictures = pack.custom_textures.iter().map(|picture| {
            let image = match mako_assets::decode_png(&picture.png) {
                Ok(image) if image.width.max(image.height) <= limit => image,
                Ok(_) => {
                    log::warn!("shader pack {}: {} is too large", pack.name, picture.path);
                    return blank.clone();
                }
                Err(error) => {
                    let path = &picture.path;
                    log::warn!("shader pack {}: cannot read {path}: {error}", pack.name);
                    return blank.clone();
                }
            };
            let view = make("custom texture", (image.width, image.height));
            write_image(queue, &view, &image.rgba);
            view
        });
        let pictures = pictures.collect();
        let drawn = wgpu::TextureUsages::RENDER_ATTACHMENT;
        Self {
            white,
            blank,
            far: texture(device, "far depth", (1, 1), DEPTH_FORMAT, drawn),
            noise,
            flat,
            pictures,
        }
    }
}

/// The renderers whose vertices the pack draws, and those it leaves alone.
pub(crate) struct Parts<'a> {
    pub world: &'a mut WorldRenderer,
    pub sky: &'a SkyRenderer,
    pub boxes: &'a BoxRenderer,
    /// The round ones below entities. `None` if they are turned off, see [`draws_blob_shadows`].
    pub shadows: Option<&'a ShadowRenderer>,
    pub entities: &'a EntityRenderer,
    pub entities_v774: &'a EntitiesV774,
    pub tiles: &'a TileRenderer,
    pub cracks: Option<&'a CrackRenderer>,
    pub outline: &'a OutlineRenderer,
    pub weather: &'a WeatherRenderer,
    pub clouds: &'a CloudRenderer,
    pub particles: &'a ParticleRenderer,
    pub water_overlay: &'a WaterOverlay,
    pub screen_overlay: &'a ScreenOverlay,
    pub timer: &'a GpuTimer,
}

/// One thing to draw, by the pack or by Mako.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// The kind of terrain, and whether it is the second half of two-phase culling.
    Terrain(usize, bool),
    /// The depth of the water, which Mako's own pipeline for it leaves out.
    WaterDepth,
    /// The second layer of grass sides, which only packs get on its own.
    Overlay(bool),
    Sky(SkyPart),
    Entities,
    /// Chests, signs, skulls, banners and the like.
    BlockEntities,
    /// What stands in the world and has no program: boxes, shadows, name tags.
    Things,
    /// Of blocks that are being broken.
    Cracks,
    Outline,
    /// Rain and snow.
    Weather,
    Lightning,
    Clouds,
    Particles,
    /// Of beacons.
    Beams,
    Hand,
    HandExtras,
}

/// What there is to draw this frame, of what is not always there.
#[derive(Debug, Clone, Copy, Default)]
struct Present {
    cracks: bool,
    /// Rain or snow, unless the pack turns them off.
    weather: bool,
    lightning: bool,
    clouds: bool,
    particles: bool,
    beams: bool,
}

impl Present {
    /// The last of the solid world, before [`Moment::Solid`].
    fn solid(self) -> Vec<Step> {
        // Cracks, the outline and name tags go on top of block entities.
        let mut steps = vec![Step::Entities, Step::BlockEntities, Step::Things];
        steps.extend(self.cracks.then_some(Step::Cracks));
        steps.push(Step::Outline);
        steps
    }

    /// Between [`Moment::Solid`] and [`Moment::Water`]. `water_depth` is whether the water needs [`Step::WaterDepth`].
    fn water(self, water_depth: bool) -> Vec<Step> {
        let mut steps = vec![Step::Terrain(TRANSLUCENT, false)];
        steps.extend(water_depth.then_some(Step::WaterDepth));
        // These do not change the depth.
        steps.extend(self.weather.then_some(Step::Weather));
        steps.extend(self.lightning.then_some(Step::Lightning));
        steps
    }

    /// Between [`Moment::Water`] and [`Moment::World`].
    fn late(self) -> Vec<Step> {
        let steps = [
            (self.clouds, Step::Clouds),
            (self.particles, Step::Particles),
            (self.beams, Step::Beams),
        ];
        let steps = steps.into_iter().filter(|(there, _)| *there);
        steps.map(|(_, step)| step).collect()
    }
}

/// Where a step draws to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Target<'a> {
    buffers: &'a [usize],
    stage: Stage,
    /// Not `colortex0` itself, but the stand-in for it in the format of the scene.
    work: bool,
}

struct Fullscreen {
    pipeline: wgpu::RenderPipeline,
    textures: Textures,
    group: Option<wgpu::BindGroup>,
}

/// The shadow map and what draws to it.
struct Shadow {
    setup: ShadowSetup,
    map: ShadowMap,
    /// Its pipelines are in the order of [`Caster`].
    look: Look,
    composites: Vec<Fullscreen>,
    /// Nothing was drawn to the map yet.
    fresh: bool,
}

/// What casts shadows: the pipelines of the shadow program.
#[derive(Debug, Clone, Copy)]
enum Caster {
    Solid,
    Cutout,
    Translucent,
    Entities,
    /// The one after `Entities`.
    TranslucentEntities,
    BlockEntities,
}

/// When the depth of the world so far goes to the `depthtex` textures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Moment {
    /// The solid world is complete, and nothing translucent was drawn.
    Solid,
    /// After the translucent terrain and the weather.
    Water,
    /// Everything but the hand.
    World,
}

/// The `depthtex` that get the depth at `moment`. `early` is whether something reads the others before they are due.
fn kept_depths(moment: Moment, early: bool) -> &'static [usize] {
    match moment {
        Moment::Solid if early => &[0, 1, 2],
        Moment::Solid => &[1],
        Moment::Water => &[2],
        Moment::World => &[0],
    }
}

/// What a program can read while it draws.
struct Reading<'a> {
    fronts: &'a Fronts,
    /// The `colortex` it draws to.
    attached: &'a [usize],
    shadow_fronts: [usize; SHADOWCOLOR_COUNT as usize],
    /// The `shadowcolor` it draws to, if it draws the shadow map.
    shadow_attached: Option<&'a [usize]>,
    source: &'a wgpu::TextureView,
    /// `normals` and `specular`.
    companions: [&'a wgpu::TextureView; 2],
    sampler: &'a wgpu::Sampler,
}

pub(crate) struct GlslPipeline {
    programs: Arc<ProgramSet>,
    scene_format: wgpu::TextureFormat,
    samplers: Samplers,
    images: Images,
    lightmap: Lightmap,
    globals: wgpu::Buffer,
    /// One for each of [`SLOTS`].
    globals_groups: Vec<wgpu::BindGroup>,
    plan: Plan,
    mipmaps: Mipmaps,
    targets: Targets,
    /// After the hand; the composites go on from here.
    mip_dirty: MipDirty,
    bridge: Bridge,
    /// Opaque, cutout and translucent.
    terrain: [Option<Look>; 3],
    sky_basic: Option<Look>,
    sky_textured: Option<Look>,
    /// Their pipelines are the depth and the color one without culling, then with it.
    clouds: Option<(Look, [[wgpu::RenderPipeline; 2]; 2])>,
    entities: Option<(Look, [wgpu::RenderPipeline; 2])>,
    block_entities: Option<Look>,
    cracks: Option<Look>,
    /// Its pipelines are for rain and snow.
    weather: Option<Look>,
    /// Whether the pack wants rain and snow at all.
    shows_weather: bool,
    particles: Option<Look>,
    hand: Option<(Look, [wgpu::RenderPipeline; 2])>,
    /// What the uniforms say about it, also if there is no shadow map.
    shadow_config: ShadowConfig,
    shadow: Option<Shadow>,
    /// Also if nothing reads the shadow map, in which case `shadow` is `None`.
    has_shadow_program: bool,
    /// See `ShadowSetup::entity_sweep`; of the last frame.
    entity_sweep: Option<Vec3>,
    prepares: Vec<Fullscreen>,
    deferred: Vec<Fullscreen>,
    composites: Vec<Fullscreen>,
    last: Option<Fullscreen>,
    /// Whether something reads the depth of the solid world before the frame is complete.
    early_depth: bool,
    /// Whether something that draws the world reads `normals` and `specular`.
    reads_companions: [bool; 2],
    sources: Option<Sources>,
    history: History,
    /// Nothing was drawn to the targets yet.
    fresh: bool,
}

/// Whether entities have the round shadows of Minecraft. `pack` is the one that draws this frame, and whether it has
/// a `shadow` program.
pub(crate) fn draws_blob_shadows(pack: Option<(&PackProperties, bool)>) -> bool {
    pack.is_none_or(|(properties, has_shadow_program)| {
        properties.effective_entity_shadow(has_shadow_program)
    })
}

/// `N` pipelines of a look, in an array.
fn pipelines<const N: usize>(look: &Look) -> Option<[wgpu::RenderPipeline; N]> {
    look.pipelines.clone().try_into().ok()
}

impl GlslPipeline {
    pub fn new(
        (device, queue): (&wgpu::Device, &GatedQueue),
        scene_format: wgpu::TextureFormat,
        size: (u32, u32),
        (programs, pack): (&Arc<ProgramSet>, &GlslPack),
        stock: &StockLayouts<'_>,
    ) -> Result<Self, String> {
        let solid = pack.gbuffers("gbuffers_terrain_solid");
        let cutout = pack.gbuffers("gbuffers_terrain_cutout");
        let water = pack.gbuffers("gbuffers_water");
        let sky_basic = pack.gbuffers("gbuffers_skybasic");
        let sky_textured = pack.gbuffers("gbuffers_skytextured");
        let clouds_program = pack.gbuffers("gbuffers_clouds");
        let entities = pack.gbuffers("gbuffers_entities");
        let block_entities = pack.gbuffers("gbuffers_block");
        let hand_program = pack.gbuffers("gbuffers_hand");
        let shows_weather = pack.properties.pack.weather.unwrap_or(true);
        let weather = pack.gbuffers("gbuffers_weather");
        let weather = weather.filter(|_| shows_weather);
        let particles = pack.gbuffers("gbuffers_particles");
        let cracks = pack.gbuffers("gbuffers_damagedblock").zip(stock.cracks);
        let limits = device.limits();
        let setup = ShadowSetup::new(pack, limits.max_texture_dimension_2d);
        let shadow_config = setup.as_ref().map_or(&pack.shadow, |setup| &setup.config);
        let shadow_config = shadow_config.clone();
        let used: Vec<&CompiledProgram> = [
            solid,
            cutout,
            water,
            sky_basic,
            sky_textured,
            clouds_program,
            entities,
            block_entities,
            hand_program,
            weather,
            particles,
            cracks.map(|(program, _)| program),
        ]
        .into_iter()
        .flatten()
        .collect();
        let plan = Plan::new(pack, &used, scene_format, device.features())?;
        let (globals_layout, samplers) = catch(device, "layout", || {
            (
                globals_layout(device),
                Samplers::new(device, &shadow_config),
            )
        })?;
        let properties = &pack.properties.pack;
        let builder = Builder {
            device,
            globals: &globals_layout,
            plan: &plan,
            properties,
            pictures: &pack.custom_textures,
            scene_format,
        };

        let blend = Some(wgpu::BlendState::ALPHA_BLENDING);
        let light = Light::new(properties);
        let shape = |adapter, stock, vertices| Shape::new(adapter, stock, vertices, light);
        let packed = Some(wgpu::VertexBufferLayout {
            array_stride: size_of::<PackedVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Uint32x3],
        });
        let blocks = Some(wgpu::VertexBufferLayout {
            array_stride: size_of::<i32>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![vertex::ENTITY => Sint32],
        });
        let sections = [packed, Some(SECTION_ID_LAYOUT), blocks];
        let terrain = |program: Option<&CompiledProgram>, kind| {
            let Some(program) = program else {
                return Ok(None);
            };
            let streams = if wgsl::reads_entity(program) { 3 } else { 2 };
            let base = shape(Adapter::Terrain, stock.world, &sections[..streams]);
            let shapes = match kind {
                OPAQUE => {
                    let overlay = shape(Adapter::TerrainOverlay, stock.world, &sections[..streams]);
                    let mut solid = base;
                    solid.extras.alpha_test = None;
                    let bias = OVERLAY_BIAS;
                    vec![solid, Shape { bias, ..overlay }]
                }
                CUTOUT => {
                    let mut cutout = base;
                    cutout.extras.one_sided = true;
                    cutout.cull = false;
                    vec![cutout]
                }
                _ => vec![Shape { blend, ..base }],
            };
            let stage = if kind == TRANSLUCENT {
                Stage::Late
            } else {
                Stage::Early
            };
            builder
                .gbuffers(program, stage, &[Source::Atlas], &shapes)
                .map(Some)
        };
        let terrain = [
            terrain(solid, OPAQUE)?,
            terrain(cutout, CUTOUT)?,
            terrain(water, TRANSLUCENT)?,
        ];

        let sky_vertices = [Some(SKY_VERTICES)];
        let sky = |adapter, blend| {
            let mut shape = shape(adapter, stock.sky, &sky_vertices);
            shape.extras.alpha_test = None;
            shape.cull = false;
            shape.depth_write = false;
            shape.blend = blend;
            shape
        };
        let additive = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::SrcAlpha,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::OVER,
        };
        let sky_basic = sky_basic
            .map(|program| {
                let shapes = [
                    sky(Adapter::SkyPlane, None),
                    sky(Adapter::SkyGlow, blend),
                    sky(Adapter::SkyStar, Some(additive)),
                ];
                builder.gbuffers(program, Stage::Early, &[Source::White], &shapes)
            })
            .transpose()?;
        let sky_textured = sky_textured
            .map(|program| {
                let shapes = [sky(Adapter::SkyBody, Some(additive))];
                builder.gbuffers(program, Stage::Early, &[Source::Sun, Source::Moon], &shapes)
            })
            .transpose()?;

        let cloud_vertices = [Some(CLOUD_VERTICES)];
        let clouds = clouds_program
            .map(|program| {
                let cloud = |cull, color| Shape {
                    cull,
                    color,
                    blend,
                    depth_write: !color,
                    ..shape(Adapter::Cloud, stock.clouds, &cloud_vertices)
                };
                let shapes = [
                    cloud(false, false),
                    cloud(false, true),
                    cloud(true, false),
                    cloud(true, true),
                ];
                let look = builder.gbuffers(program, Stage::Late, &[Source::White], &shapes)?;
                let [depth, color, culled_depth, culled_color] =
                    pipelines(&look).ok_or("clouds: a pipeline is missing")?;
                Ok::<_, String>((look, [[depth, color], [culled_depth, culled_color]]))
            })
            .transpose()?;

        let entity_vertices = [Some(ENTITY_VERTICES), Some(ENTITY_PACK_VERTICES)];
        let entity = |program: Option<&CompiledProgram>, stage| {
            let Some(program) = program else {
                return Ok(None);
            };
            let solid = shape(Adapter::Entity, stock.entities, &entity_vertices);
            let translucent = Shape {
                cull: false,
                blend,
                depth_write: false,
                ..solid
            };
            let shapes = [solid, translucent];
            let look = builder.gbuffers(program, stage, &[Source::Sheet], &shapes)?;
            let made = pipelines(&look).ok_or("entities: a pipeline is missing")?;
            Ok::<_, String>(Some((look, made)))
        };
        let entities = entity(entities, Stage::Early)?;
        let hand = entity(hand_program, Stage::Late)?;

        let tile_vertices = [Some(TILE_VERTICES), Some(TILE_NORMALS)];
        let block_entities = block_entities
            .map(|program| {
                // As in Mako's own pipeline: the faces do not all wind the same way.
                let tile = Shape {
                    cull: false,
                    ..shape(Adapter::Tile, stock.tiles, &tile_vertices)
                };
                builder.gbuffers(program, Stage::Early, &[Source::Tiles], &[tile])
            })
            .transpose()?;
        let cracks = cracks
            .map(|(program, stock)| {
                let shape = shape(Adapter::Crack, stock, &CRACK_PACK_VERTICES).cracks();
                builder.gbuffers(program, Stage::Early, &[Source::Cracks], &[shape])
            })
            .transpose()?;
        let streaks = [Some(STREAK_INSTANCES)];
        let weather_look = weather
            .map(|program| {
                let shapes = [Adapter::Rain, Adapter::Snow]
                    .map(|adapter| shape(adapter, stock.weather, &streaks).weather());
                let sources = &[Source::Rain, Source::Snow];
                builder.gbuffers(program, Stage::Late, sources, &shapes)
            })
            .transpose()?;
        let instances = [Some(PARTICLE_INSTANCES)];
        let particle_look = particles
            .map(|program| {
                let shape = shape(Adapter::Particle, stock.particles, &instances).particles();
                builder.gbuffers(program, Stage::Late, &PARTICLE_SOURCES, &[shape])
            })
            .transpose()?;
        let shadow_look = |program: &CompiledProgram| {
            let streams = if wgsl::reads_entity(program) { 3 } else { 2 };
            let caster = |adapter, stock, vertices| shape(adapter, stock, vertices).caster();
            let terrain = caster(Adapter::Terrain, stock.world, &sections[..streams]);
            let mut solid = terrain;
            solid.extras.alpha_test = None;
            let entity = caster(Adapter::Entity, stock.entities, &entity_vertices);
            let tile = caster(Adapter::Tile, stock.tiles, &tile_vertices);
            // In the order of `Caster`.
            let shapes = [solid, terrain, terrain, entity, entity, tile];
            let sources = &[Source::Atlas, Source::Sheet, Source::Tiles];
            builder.gbuffers(program, Stage::ShadowMap, sources, &shapes)
        };
        let shadow = match (setup, &plan.shadow, pack.program(Program::Shadow)) {
            (Some(setup), Some(shadow), Some(program)) => {
                let look = shadow_look(program)?;
                let composites = builder.fullscreens(pack, |program| {
                    matches!(program, Program::ShadowComposite(_))
                })?;
                let map = catch(device, "shadow map", || {
                    ShadowMap::new(device, &setup.config, shadow.colors)
                })?;
                Some(Shadow {
                    setup,
                    map,
                    look,
                    composites,
                    fresh: true,
                })
            }
            _ => None,
        };

        let prepares =
            builder.fullscreens(pack, |program| matches!(program, Program::Prepare(_)))?;
        let deferred =
            builder.fullscreens(pack, |program| matches!(program, Program::Deferred(_)))?;
        let composites =
            builder.fullscreens(pack, |program| matches!(program, Program::Composite(_)))?;
        let early_depth = !deferred.is_empty()
            || [water, weather, clouds_program, particles, hand_program]
                .into_iter()
                .flatten()
                .any(|program| program.textures.contains(&DEPTHTEX0_BINDING));
        let last = pack
            .program(Program::Final)
            .map(|program| {
                let screen = wgpu::ColorTargetState {
                    format: scene_format,
                    blend: None,
                    write_mask: if program.outputs.contains(&0) {
                        wgpu::ColorWrites::COLOR
                    } else {
                        wgpu::ColorWrites::empty()
                    },
                };
                builder.fullscreen(program, Some(screen))
            })
            .transpose()?;
        let bridge = builder.bridge()?;

        let reads = |program: &CompiledProgram, binding| {
            program.textures.contains(&binding) && !program.custom_textures.contains_key(&binding)
        };
        let reads_noise = pack
            .programs
            .iter()
            .any(|program| reads(program, NOISETEX_BINDING));
        let reads_companions = [NORMALS_BINDING, SPECULAR_BINDING].map(|binding| {
            let mut drawing = used.iter().copied().chain(pack.program(Program::Shadow));
            drawing.any(|program| reads(program, binding))
        });
        let (images, lightmap, globals, globals_groups, mipmaps, targets) =
            catch(device, "targets", || {
                let globals = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("glsl pack globals"),
                    size: SLOTS.len() as u64 * GLOBALS_STRIDE,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let groups = (0..SLOTS.len() as u64).map(|slot| {
                    device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("glsl pack globals"),
                        layout: &globals_layout,
                        entries: &[wgpu::BindGroupEntry {
                            binding: GLOBALS_BINDING,
                            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                buffer: &globals,
                                offset: slot * GLOBALS_STRIDE,
                                size: NonZeroU64::new(GLOBALS_SIZE),
                            }),
                        }],
                    })
                });
                let groups: Vec<_> = groups.collect();
                let images = Images::new(device, queue, pack, reads_noise);
                let mipped = plan.buffers.iter().zip(plan.mipmaps);
                let mipped = mipped.filter_map(|(buffer, on)| Some(buffer.filter(|_| on)?.format));
                let mipmaps = Mipmaps::new(device, mipped);
                let targets = Targets::new(device, &plan, &mipmaps, scene_format, size);
                let lightmap = Lightmap::new(device);
                (images, lightmap, globals, groups, mipmaps, targets)
            })?;
        Ok(Self {
            programs: programs.clone(),
            scene_format,
            samplers,
            images,
            lightmap,
            globals,
            globals_groups,
            plan,
            mipmaps,
            targets,
            mip_dirty: MipDirty::ALL,
            bridge,
            terrain,
            sky_basic,
            sky_textured,
            clouds,
            entities,
            block_entities,
            cracks,
            weather: weather_look,
            shows_weather,
            particles: particle_look,
            hand,
            shadow_config,
            shadow,
            has_shadow_program: pack.program(Program::Shadow).is_some(),
            entity_sweep: None,
            prepares,
            deferred,
            composites,
            last,
            early_depth,
            reads_companions,
            sources: None,
            history: History::new(CustomUniforms::new(&pack.properties.custom)),
            fresh: true,
        })
    }

    pub fn runs(&self, programs: &Arc<ProgramSet>) -> bool {
        Arc::ptr_eq(&self.programs, programs)
    }

    pub fn resize(&mut self, device: &wgpu::Device, size: (u32, u32)) -> Result<(), String> {
        if self.targets.size != size {
            self.targets = catch(device, "targets", || {
                Targets::new(device, &self.plan, &self.mipmaps, self.scene_format, size)
            })?;
            self.sources = None;
            self.mip_dirty = MipDirty::ALL;
            self.fresh = true;
        }
        Ok(())
    }

    /// What `mc_Entity` is per block, if a terrain program reads it.
    pub fn entity_table(&self) -> Option<EntityTable> {
        let shadow = self.shadow.iter().map(|shadow| &shadow.look);
        let mut looks = self.terrain.iter().flatten().chain(shadow);
        let read = looks.any(|look| look.entities);
        let ids = self.programs.glsl.as_ref().filter(|_| read)?;
        Some(entity_table(&ids.block_ids))
    }

    /// Whether an opaque tile draw or a tile shadow caster needs the extra stream.
    pub fn draws_tiles(&self) -> bool {
        self.block_entities.is_some()
            || self
                .shadow
                .as_ref()
                .is_some_and(|shadow| shadow.setup.parts.block_entities)
    }

    /// Whether the pack draws entities, their shadows or the hand.
    pub fn draws_entities(&self) -> bool {
        let shadow = self.shadow.as_ref();
        self.entities.is_some()
            || self.hand.is_some()
            || shadow.is_some_and(|shadow| shadow.setup.parts.entities)
    }

    /// What [`draws_blob_shadows`] wants to know.
    pub fn blob_shadow_rules(&self) -> Option<(&PackProperties, bool)> {
        let pack = self.programs.glsl.as_ref()?;
        Some((&pack.properties.pack, self.has_shadow_program))
    }

    /// Which way and how far entities cast shadows. `None` if they do not.
    pub fn entity_sweep(&self) -> Option<Vec3> {
        self.entity_sweep
    }

    /// Whether `prepare` has a use for [`Sources::normals`] and [`Sources::specular`].
    pub fn reads_companions(&self) -> [bool; 2] {
        self.reads_companions
    }

    pub fn draws_sky(&self) -> bool {
        self.sky_basic.is_some()
    }

    /// Returns what `WorldRenderer::prepare_shadow` needs if the light sees any terrain.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        frame: &GlslFrame<'_>,
        lighting: &Lighting,
        sources: Sources,
    ) -> Option<(Mat4, Option<f32>)> {
        let globals = frame.globals(self.targets.size, &self.shadow_config, &mut self.history);
        let mut bytes = vec![0; globals.len() * GLOBALS_STRIDE as usize];
        for (slot, globals) in bytes.chunks_mut(GLOBALS_STRIDE as usize).zip(&globals) {
            slot[..size_of::<MakoPackGlobals>()].copy_from_slice(bytemuck::bytes_of(globals));
        }
        queue.write_buffer(&self.globals, 0, &bytes);
        self.lightmap.update(queue, lighting);
        if self.sources.as_ref() != Some(&sources) {
            self.bind_textures(device, &sources);
            self.sources = Some(sources);
        }
        let setup = &self.shadow.as_ref()?.setup;
        self.entity_sweep = setup.entity_sweep(frame.environment.angle);
        (setup.parts.terrain || setup.parts.translucent)
            .then(|| (frame.shadow_view_proj(&setup.config), setup.reach()))
    }

    /// The texture a program gets for `binding`.
    fn view<'a>(&'a self, binding: u32, reading: &Reading<'a>) -> &'a wgpu::TextureView {
        let images = &self.images;
        let map = self.shadow.as_ref().map(|shadow| &shadow.map);
        let index = |first: u32, count: u32| {
            let index = binding.checked_sub(first).filter(|index| *index < count);
            index.map(|index| index as usize)
        };
        if let Some(n) = index(DEPTHTEX0_BINDING, DEPTHTEX_COUNT) {
            return self.targets.depths[n].as_ref().unwrap_or(&images.far);
        }
        if let Some(n) = index(SHADOWTEX0_BINDING, SHADOWTEX_COUNT) {
            let map = map.filter(|_| reading.shadow_attached.is_none());
            return map.map_or(
                &images.far,
                |map| {
                    if n == 0 { &map.depth } else { &map.opaque }
                },
            );
        }
        if let Some(n) = index(SHADOWCOLOR0_BINDING, SHADOWCOLOR_COUNT) {
            let attached = reading.shadow_attached.unwrap_or(&[]);
            let copies = map.and_then(|map| map.colors[n].as_ref());
            let copies = copies.filter(|_| !attached.contains(&n));
            return copies.map_or(&images.blank, |copies| &copies[reading.shadow_fronts[n]]);
        }
        match binding {
            TEXTURE_BINDING => reading.source,
            LIGHTMAP_BINDING => self.lightmap.view(),
            NOISETEX_BINDING => images.noise.as_ref().unwrap_or(&images.blank),
            NORMALS_BINDING => reading.companions[0],
            SPECULAR_BINDING => reading.companions[1],
            _ => {
                let buffer = (0..COLORS).find(|n| colortex_binding(*n as u32) == Some(binding));
                let buffer = buffer.filter(|n| !reading.attached.contains(n));
                buffer
                    .and_then(|n| Some(&self.targets.sampled[n].as_ref()?[reading.fronts[n]]))
                    .unwrap_or(&images.blank)
            }
        }
    }

    /// What a fullscreen program reads. Its `texture` is `colortex0`.
    fn screen_reading<'a>(
        &'a self,
        fronts: &'a Fronts,
        shadow_fronts: [usize; SHADOWCOLOR_COUNT as usize],
    ) -> Reading<'a> {
        let source = self.targets.sampled[0].as_ref();
        Reading {
            fronts,
            attached: &[],
            shadow_fronts,
            shadow_attached: None,
            source: source.map_or(&self.images.blank, |copies| &copies[fronts[0]]),
            companions: [&self.images.flat, &self.images.blank],
            sampler: &self.samplers.linear,
        }
    }

    /// Group 1 for a program.
    fn textures(
        &self,
        device: &wgpu::Device,
        textures: &Textures,
        reading: &Reading<'_>,
    ) -> wgpu::BindGroup {
        let views = textures.reads.iter().map(|binding| {
            let view = match textures.pictures.get(binding) {
                Some(at) => self.images.pictures.get(*at).unwrap_or(&self.images.blank),
                None => self.view(*binding, reading),
            };
            wgpu::BindGroupEntry {
                binding: *binding,
                resource: wgpu::BindingResource::TextureView(view),
            }
        });
        let samplers = [
            (LINEAR_SAMPLER_BINDING, reading.sampler),
            (NEAREST_SAMPLER_BINDING, &self.samplers.nearest),
            (SMOOTH_SAMPLER_BINDING, &self.samplers.linear),
            (REPEAT_SAMPLER_BINDING, &self.samplers.repeat),
            (PIXEL_REPEAT_SAMPLER_BINDING, &self.samplers.pixel_repeat),
            (PIXEL_SAMPLER_BINDING, &self.samplers.nearest),
            (SHADOW_CMP_SAMPLER_BINDING, &self.samplers.compare),
        ];
        let samplers = samplers.map(|(binding, sampler)| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::Sampler(sampler),
        });
        let entries: Vec<_> = views.chain(samplers).collect();
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glsl pack textures"),
            layout: &textures.layout,
            entries: &entries,
        })
    }

    fn fronts(&self, stage: Stage) -> &Fronts {
        match stage {
            Stage::ShadowMap | Stage::Early => &self.plan.early,
            Stage::Late => &self.plan.late,
        }
    }

    fn bind_textures(&mut self, device: &wgpu::Device, sources: &Sources) {
        // What everything but the shadow programs themselves reads.
        let shadow_fronts = self.plan.shadow.as_ref().map(|shadow| shadow.fronts);
        let shadow_fronts = shadow_fronts.unwrap_or_default();
        let white = &self.images.white;
        let falling = |snow: usize| sources.weather.as_ref().map_or(white, |views| &views[snow]);
        let groups = |look: &Look| -> Vec<_> {
            let on_map = look.stage == Stage::ShadowMap;
            let made = look.sources.iter().map(|source| {
                let reading = Reading {
                    fronts: self.fronts(look.stage),
                    attached: if on_map { &[] } else { &look.buffers },
                    shadow_fronts,
                    shadow_attached: on_map.then_some(&look.buffers),
                    source: match source {
                        Source::White => white,
                        Source::Atlas | Source::Cracks => &sources.atlas,
                        Source::Sheet => &sources.sheet,
                        Source::Tiles => &sources.tiles,
                        Source::Sun => &sources.sun,
                        Source::Moon => &sources.moon,
                        Source::Rain => falling(0),
                        Source::Snow => falling(1),
                        Source::Particles(layer) => {
                            sources.particles[*layer].as_ref().unwrap_or(white)
                        }
                    },
                    // Only blocks have them.
                    companions: match source {
                        Source::Atlas | Source::Cracks | Source::Particles(ATLAS) => [
                            sources.normals.as_ref().unwrap_or(&self.images.flat),
                            sources.specular.as_ref().unwrap_or(&self.images.blank),
                        ],
                        _ => [&self.images.flat, &self.images.blank],
                    },
                    // As in Mako's own pipelines: rain falls by moving its texture, which has to repeat.
                    sampler: match source {
                        Source::Cracks => &self.samplers.full_size,
                        Source::Rain | Source::Snow => &self.samplers.repeat,
                        Source::Particles(_) => &self.samplers.nearest,
                        _ => &self.samplers.atlas,
                    },
                };
                self.textures(device, &look.textures, &reading)
            });
            made.collect()
        };
        let made: Vec<_> = self.looks().map(|look| look.map(groups)).collect();
        let fullscreen = |program: &Fullscreen, fronts: &Fronts, shadow_fronts| {
            let reading = self.screen_reading(fronts, shadow_fronts);
            self.textures(device, &program.textures, &reading)
        };
        let all = |programs: &[Fullscreen], turns: &[Turn<COLORS>]| -> Vec<_> {
            let programs = programs.iter().zip(turns);
            programs
                .map(|(program, turn)| fullscreen(program, &turn.fronts, shadow_fronts))
                .collect()
        };
        let prepares = all(&self.prepares, &self.plan.prepares);
        let deferred = all(&self.deferred, &self.plan.deferred);
        let composites = all(&self.composites, &self.plan.composites);
        let shadow_composites: Vec<_> = match (&self.shadow, &self.plan.shadow) {
            (Some(shadow), Some(plan)) => {
                let programs = shadow.composites.iter().zip(&plan.composites);
                programs
                    .map(|(program, turn)| fullscreen(program, &self.plan.early, turn.fronts))
                    .collect()
            }
            _ => Vec::new(),
        };
        let last = self.last.as_ref();
        let last = last.map(|program| fullscreen(program, &self.plan.last, shadow_fronts));
        let bridge = |before: &wgpu::TextureView, after: &wgpu::TextureView| {
            let entry = |binding, view| wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::TextureView(view),
            };
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("colortex0 bridge"),
                layout: &self.bridge.layout,
                entries: &[entry(0, before), entry(1, after)],
            })
        };
        let blank = &self.images.blank;
        let work = self.targets.work.as_ref();
        let show_group = work.map(|work| bridge(&work.before, blank));
        let back_group = work.map(|work| bridge(&work.before, &work.view));
        let last_group = self.targets.colors[0]
            .as_ref()
            .map(|copies| bridge(&copies[self.plan.last[0]], blank));

        for (look, groups) in self.looks_mut().into_iter().zip(made) {
            if let (Some(look), Some(groups)) = (look, groups) {
                look.groups = groups;
            }
        }
        let shadow = self.shadow.iter_mut().flat_map(|s| &mut s.composites);
        for (programs, groups) in [
            (&mut self.prepares, prepares),
            (&mut self.deferred, deferred),
            (&mut self.composites, composites),
        ] {
            for (program, group) in programs.iter_mut().zip(groups) {
                program.group = Some(group);
            }
        }
        for (program, group) in shadow.zip(shadow_composites) {
            program.group = Some(group);
        }
        if let Some(program) = &mut self.last {
            program.group = last;
        }
        self.bridge.show_group = show_group;
        self.bridge.back_group = back_group;
        self.bridge.last_group = last_group;
    }

    /// In the same order as `looks_mut`.
    fn looks(&self) -> impl Iterator<Item = Option<&Look>> {
        let [opaque, cutout, translucent] = &self.terrain;
        [
            opaque.as_ref(),
            cutout.as_ref(),
            translucent.as_ref(),
            self.sky_basic.as_ref(),
            self.sky_textured.as_ref(),
            self.clouds.as_ref().map(|(look, _)| look),
            self.entities.as_ref().map(|(look, _)| look),
            self.block_entities.as_ref(),
            self.cracks.as_ref(),
            self.weather.as_ref(),
            self.particles.as_ref(),
            self.hand.as_ref().map(|(look, _)| look),
            self.shadow.as_ref().map(|shadow| &shadow.look),
        ]
        .into_iter()
    }

    fn looks_mut(&mut self) -> [Option<&mut Look>; 13] {
        let [opaque, cutout, translucent] = &mut self.terrain;
        [
            opaque.as_mut(),
            cutout.as_mut(),
            translucent.as_mut(),
            self.sky_basic.as_mut(),
            self.sky_textured.as_mut(),
            self.clouds.as_mut().map(|(look, _)| look),
            self.entities.as_mut().map(|(look, _)| look),
            self.block_entities.as_mut(),
            self.cracks.as_mut(),
            self.weather.as_mut(),
            self.particles.as_mut(),
            self.hand.as_mut().map(|(look, _)| look),
            self.shadow.as_mut().map(|shadow| &mut shadow.look),
        ]
    }

    /// The pack's program for `step`, if it has one.
    fn look(&self, step: Step) -> Option<&Look> {
        match step {
            Step::Terrain(kind, _) => self.terrain[kind].as_ref(),
            Step::Overlay(_) => self.terrain[OPAQUE].as_ref(),
            Step::Sky(SkyPart::Base | SkyPart::Stars) => self.sky_basic.as_ref(),
            Step::Sky(SkyPart::Sun | SkyPart::Moon) => self.sky_textured.as_ref(),
            Step::Entities => self.entities.as_ref().map(|(look, _)| look),
            Step::BlockEntities => self.block_entities.as_ref(),
            Step::Cracks => self.cracks.as_ref(),
            Step::Weather => self.weather.as_ref(),
            Step::Particles => self.particles.as_ref(),
            Step::Clouds => self.clouds.as_ref().map(|(look, _)| look),
            Step::Hand => self.hand.as_ref().map(|(look, _)| look),
            Step::Sky(SkyPart::Layers)
            | Step::WaterDepth
            | Step::Things
            | Step::Outline
            | Step::Lightning
            | Step::Beams
            | Step::HandExtras => None,
        }
    }

    fn target(&self, step: Step) -> Target<'_> {
        match self.look(step) {
            Some(look) => Target {
                buffers: &look.buffers,
                stage: look.stage,
                work: false,
            },
            None => Target {
                buffers: SCENE,
                stage: match step {
                    Step::Terrain(kind, _) if kind != TRANSLUCENT => Stage::Early,
                    Step::Overlay(_)
                    | Step::Sky(_)
                    | Step::Entities
                    | Step::BlockEntities
                    | Step::Things
                    | Step::Cracks
                    | Step::Outline => Stage::Early,
                    _ => Stage::Late,
                },
                work: self.targets.work.is_some(),
            },
        }
    }

    /// Clears the targets and draws the world and the hand. `depth` is what Mako draws depth to.
    pub fn draw_world(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        parts: &mut Parts<'_>,
        depth: &wgpu::TextureView,
        fog: [f32; 3],
    ) -> Option<Readback> {
        self.clear(encoder, depth, fog);
        self.draw_shadow_map(encoder, parts);
        let mut dirty = MipDirty::ALL;
        self.fullscreen(encoder, &mut dirty, &self.prepares, &self.plan.prepares);
        parts.timer.mark_encoder(encoder, Section::Post);
        let mut readback = None;
        let culls = parts.world.culls_this_frame();
        let late = parts.world.culls_on_gpu();
        let present = Present {
            cracks: parts.cracks.is_some_and(CrackRenderer::is_active),
            weather: self.shows_weather && parts.weather.has_streaks(),
            lightning: parts.weather.has_bolts(),
            clouds: parts.clouds.is_active(),
            particles: parts.particles.is_active(),
            beams: parts.tiles.has_beams(),
        };
        let mut steps = vec![
            Step::Terrain(OPAQUE, false),
            Step::Overlay(false),
            Step::Terrain(CUTOUT, false),
        ];
        if culls && parts.world.cull_splits() {
            self.run(encoder, &mut dirty, parts, depth, &steps, false);
            steps.clear();
            readback = parts.world.cull_late(encoder);
            parts.timer.mark_encoder(encoder, Section::Cull);
        }
        if late {
            steps.extend([
                Step::Terrain(OPAQUE, true),
                Step::Overlay(true),
                Step::Terrain(CUTOUT, true),
            ]);
        }
        let sky = SkyPart::ALL.into_iter();
        steps.extend(sky.filter(|part| parts.sky.shows(*part)).map(Step::Sky));
        steps.extend(present.solid());
        self.run(encoder, &mut dirty, parts, depth, &steps, false);
        self.keep_depths(encoder, depth, Moment::Solid);
        if !self.deferred.is_empty() {
            self.fullscreen(encoder, &mut dirty, &self.deferred, &self.plan.deferred);
            parts.timer.mark_encoder(encoder, Section::Post);
        }
        let steps = present.water(self.terrain[TRANSLUCENT].is_none());
        self.run(encoder, &mut dirty, parts, depth, &steps, false);
        self.keep_depths(encoder, depth, Moment::Water);
        self.run(encoder, &mut dirty, parts, depth, &present.late(), false);
        self.keep_depths(encoder, depth, Moment::World);
        let mut steps = Vec::new();
        if parts.entities.has_hand() {
            steps.push(Step::Hand);
        }
        if parts.entities.has_hand()
            || parts.entities_v774.has_hand()
            || parts.water_overlay.is_active()
            || parts.screen_overlay.is_active()
        {
            steps.push(Step::HandExtras);
        }
        self.run(encoder, &mut dirty, parts, depth, &steps, true);
        self.mip_dirty = dirty;
        readback
    }

    fn draw_shadow_map(&mut self, encoder: &mut wgpu::CommandEncoder, parts: &Parts<'_>) {
        let Some(shadow) = &self.shadow else {
            return;
        };
        let casts = shadow.setup.parts;
        shadow.map.clear(encoder, shadow.fresh);
        let views: Vec<_> = shadow
            .look
            .buffers
            .iter()
            .map(|n| shadow.map.colors[*n].as_ref())
            .map(|copies| copies.map(|copies| color_attachment(&copies[0], wgpu::LoadOp::Load)))
            .collect();
        let descriptor = wgpu::RenderPassDescriptor {
            label: Some("glsl pack shadow"),
            color_attachments: &views,
            depth_stencil_attachment: Some(depth_attachment(&shadow.map.depth, false)),
            ..Default::default()
        };
        let terrain = |pass: &mut wgpu::RenderPass<'_>, kind, caster: Caster, slot| {
            self.bind(pass, slot, shadow.look.groups.first());
            let look = PackTerrain {
                pipeline: &shadow.look.pipelines[caster as usize],
                group: STOCK_GROUP,
                entities: shadow.look.entities,
            };
            parts.world.draw_shadow(pass, kind, &look);
        };
        {
            let mut pass = encoder.begin_render_pass(&descriptor);
            if casts.terrain {
                terrain(&mut pass, OPAQUE, Caster::Solid, Slot::ShadowSolid);
                terrain(&mut pass, CUTOUT, Caster::Cutout, Slot::ShadowCutout);
            }
            let (first, last) = (Caster::Entities, Caster::TranslucentEntities);
            let pipelines = &shadow.look.pipelines[first as usize..=last as usize];
            if let (true, Ok(pipelines)) = (casts.entities, pipelines.try_into()) {
                self.bind(&mut pass, Slot::ShadowEntities, shadow.look.groups.get(1));
                let group = STOCK_GROUP;
                let look = PackEntities { pipelines, group };
                parts.entities.draw_pack(&mut pass, &look);
            }
            if casts.block_entities {
                let group = shadow.look.groups.get(2);
                self.bind(&mut pass, Slot::ShadowBlockEntities, group);
                let pipeline = &shadow.look.pipelines[Caster::BlockEntities as usize];
                parts
                    .tiles
                    .draw_opaque_with(&mut pass, pipeline, STOCK_GROUP);
            }
        }
        shadow.map.keep_opaque(encoder);
        if casts.translucent {
            let mut pass = encoder.begin_render_pass(&descriptor);
            let (caster, slot) = (Caster::Translucent, Slot::ShadowTranslucent);
            terrain(&mut pass, TRANSLUCENT, caster, slot);
        }
        if let Some(plan) = &self.plan.shadow {
            let colors = &shadow.map.colors;
            let screen = &self.globals_groups[Slot::ShadowScreen as usize];
            run_fullscreen(
                encoder,
                &shadow.composites,
                &plan.composites,
                colors,
                screen,
            );
            let size = (shadow.map.resolution, shadow.map.resolution);
            // The next frame starts with the first copy; this one goes on with the second, which stays as it is.
            for n in &plan.carry {
                if let Some([main, alt]) = &colors[*n] {
                    copy(encoder, alt, main, size);
                }
            }
        }
        if let Some(shadow) = &mut self.shadow {
            shadow.fresh = false;
        }
    }

    /// Makes the mip levels of those `buffers` whose current copy has changed. Has to come before the pass that
    /// reads them.
    fn make_mips(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        dirty: &mut MipDirty,
        buffers: impl Iterator<Item = usize>,
        fronts: &Fronts,
    ) {
        for n in buffers {
            if let Some(chains) = &self.targets.mips[n]
                && dirty.take(n)
            {
                chains[fronts[n]].make(encoder);
            }
        }
    }

    /// Runs programs over the whole screen.
    fn fullscreen(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        dirty: &mut MipDirty,
        programs: &[Fullscreen],
        turns: &[Turn<COLORS>],
    ) {
        let screen = &self.globals_groups[Slot::Screen as usize];
        for (program, turn) in programs.iter().zip(turns) {
            let reads = color_reads(&program.textures.reads, true);
            self.make_mips(encoder, dirty, reads, &turn.fronts);
            let (program, turns) = (std::slice::from_ref(program), std::slice::from_ref(turn));
            run_fullscreen(encoder, program, turns, &self.targets.colors, screen);
            dirty.turned(turn);
        }
    }

    fn clear(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        depth: &wgpu::TextureView,
        fog: [f32; 3],
    ) {
        if self.fresh {
            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("far depth"),
                depth_stencil_attachment: Some(depth_attachment(&self.images.far, true)),
                ..Default::default()
            });
        }
        for (n, (copies, buffer)) in self
            .targets
            .colors
            .iter()
            .zip(&self.plan.buffers)
            .enumerate()
        {
            let (Some(copies), Some(buffer)) = (copies, buffer) else {
                continue;
            };
            let clears = buffer.clear || self.fresh;
            let load = if clears {
                wgpu::LoadOp::Clear(buffer.clear_value(n, fog))
            } else {
                wgpu::LoadOp::Load
            };
            let used = if self.plan.doubled[n] { 2 } else { 1 };
            for (at, copy) in copies.iter().take(used).enumerate() {
                let with_depth = n == 0 && at == 0;
                if !clears && !with_depth {
                    continue;
                }
                encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("glsl pack clear"),
                    color_attachments: &[Some(color_attachment(copy, load))],
                    depth_stencil_attachment: with_depth.then(|| depth_attachment(depth, true)),
                    ..Default::default()
                });
            }
        }
        self.fresh = false;
    }

    fn keep_depths(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        depth: &wgpu::TextureView,
        moment: Moment,
    ) {
        for into in kept_depths(moment, self.early_depth) {
            if let Some(kept) = &self.targets.depths[*into] {
                copy(encoder, depth, kept, self.targets.size);
            }
        }
    }

    /// Draws `steps` with as few passes as their targets allow.
    fn run(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        dirty: &mut MipDirty,
        parts: &Parts<'_>,
        depth: &wgpu::TextureView,
        steps: &[Step],
        mut clear_depth: bool,
    ) {
        for steps in steps.chunk_by(|a, b| self.target(*a) == self.target(*b)) {
            let Some(first) = steps.first() else {
                continue;
            };
            let target = self.target(*first);
            let fronts = self.fronts(target.stage);
            for look in steps.iter().filter_map(|step| self.look(*step)) {
                // What it draws to is not bound, see `view`.
                let reads = color_reads(&look.textures.reads, false);
                let reads = reads.filter(|n| !target.buffers.contains(n));
                self.make_mips(encoder, dirty, reads, fronts);
            }
            let work = self.targets.work.as_ref().filter(|_| target.work);
            if let Some(work) = work {
                self.lend(encoder, work, fronts[0]);
            }
            let load = wgpu::LoadOp::Load;
            let views: Vec<_> = match work {
                Some(work) => vec![Some(color_attachment(&work.view, load))],
                None => target
                    .buffers
                    .iter()
                    .map(|n| {
                        let copies = self.targets.colors[*n].as_ref()?;
                        Some(color_attachment(&copies[fronts[*n]], load))
                    })
                    .collect(),
            };
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("glsl pack world"),
                    color_attachments: &views,
                    depth_stencil_attachment: Some(depth_attachment(depth, clear_depth)),
                    timestamp_writes: parts.timer.pass_writes(Section::World),
                    ..Default::default()
                });
                clear_depth = false;
                for step in steps {
                    self.step(&mut pass, parts, *step);
                }
            }
            if work.is_some() {
                self.take_back(encoder, fronts[0]);
            }
            dirty.drawn(target.buffers);
        }
    }

    /// Gives Mako's own pipelines a `colortex0` they can draw to.
    fn lend(&self, encoder: &mut wgpu::CommandEncoder, work: &Work, front: usize) {
        let (Some(copies), Some(group)) = (&self.targets.colors[0], &self.bridge.show_group) else {
            return;
        };
        copy(encoder, &copies[front], &work.before, self.targets.size);
        fill(
            encoder,
            &work.view,
            &self.bridge.show,
            &[group],
            CLEAR_BLACK,
        );
    }

    fn take_back(&self, encoder: &mut wgpu::CommandEncoder, front: usize) {
        if let (Some(copies), Some(pipeline), Some(group)) = (
            &self.targets.colors[0],
            &self.bridge.back,
            &self.bridge.back_group,
        ) {
            let load = wgpu::LoadOp::Load;
            fill(encoder, &copies[front], pipeline, &[group], load);
        }
    }

    fn bind(&self, pass: &mut wgpu::RenderPass<'_>, slot: Slot, group: Option<&wgpu::BindGroup>) {
        pass.set_bind_group(GLOBALS_GROUP, &self.globals_groups[slot as usize], &[]);
        pass.set_bind_group(TEXTURES_GROUP, group, &[]);
    }

    fn step(&self, pass: &mut wgpu::RenderPass<'_>, parts: &Parts<'_>, step: Step) {
        let look = self.look(step);
        let first = look.and_then(|look| look.groups.first());
        let section = match step {
            Step::Terrain(kind, late) => {
                let slot = match kind {
                    OPAQUE => Slot::Solid,
                    CUTOUT => Slot::Cutout,
                    _ => Slot::Translucent,
                };
                let look = look.map(|look| {
                    self.bind(pass, slot, first);
                    PackTerrain {
                        pipeline: &look.pipelines[0],
                        group: STOCK_GROUP,
                        entities: look.entities,
                    }
                });
                parts.world.draw_kind(pass, kind, late, look.as_ref());
                match kind {
                    OPAQUE => Section::TerrainOpaque,
                    CUTOUT => Section::TerrainCutout,
                    _ => Section::Translucent,
                }
            }
            Step::WaterDepth => {
                parts.world.draw_translucent_depth(pass);
                Section::Translucent
            }
            Step::Overlay(late) => {
                if let Some(look) = look {
                    self.bind(pass, Slot::Solid, first);
                    let look = PackTerrain {
                        pipeline: &look.pipelines[1],
                        group: STOCK_GROUP,
                        entities: look.entities,
                    };
                    parts.world.draw_kind(pass, OPAQUE, late, Some(&look));
                }
                Section::TerrainOpaque
            }
            Step::Sky(part) => {
                match look {
                    Some(look) => self.sky(pass, parts.sky, part, look),
                    None => parts.sky.draw_part(part, pass),
                }
                Section::Sky
            }
            Step::Entities => {
                if let Some((_, pipelines)) = &self.entities {
                    self.bind(pass, Slot::Entities, first);
                    let group = STOCK_GROUP;
                    let look = PackEntities { pipelines, group };
                    parts.entities.draw_pack(pass, &look);
                }
                Section::Entities
            }
            Step::BlockEntities => {
                match look {
                    Some(look) => {
                        self.bind(pass, Slot::BlockEntities, first);
                        let pipeline = &look.pipelines[0];
                        parts.tiles.draw_opaque_with(pass, pipeline, STOCK_GROUP);
                    }
                    None => parts.tiles.draw_opaque(pass),
                }
                Section::BlockEntities
            }
            Step::Things => {
                parts.boxes.draw(pass);
                if let Some(shadows) = parts.shadows {
                    shadows.draw(pass);
                }
                parts.entities_v774.draw(pass);
                if self.entities.is_some() {
                    parts.entities.draw_extras(pass);
                } else {
                    parts.entities.draw(pass);
                }
                Section::Entities
            }
            Step::Cracks => {
                match (parts.cracks, look) {
                    (Some(cracks), Some(look)) => {
                        self.bind(pass, Slot::Cracks, first);
                        cracks.draw_pack(pass, &look.pipelines[0], STOCK_GROUP);
                    }
                    (Some(cracks), None) => cracks.draw(pass),
                    (None, _) => {}
                }
                Section::BlockEntities
            }
            Step::Outline => {
                parts.outline.draw(pass);
                Section::BlockEntities
            }
            Step::Weather => {
                match look {
                    Some(look) => {
                        let kinds = look.pipelines.iter().zip(&look.groups);
                        for ((pipeline, textures), snow) in kinds.zip([false, true]) {
                            self.bind(pass, Slot::Weather, Some(textures));
                            parts.weather.draw_pack(pass, snow, pipeline, STOCK_GROUP);
                        }
                    }
                    None => parts.weather.draw_streaks(pass),
                }
                Section::Weather
            }
            Step::Lightning => {
                parts.weather.draw_lightning(pass);
                Section::Weather
            }
            Step::Clouds => {
                match &self.clouds {
                    Some((_, pipelines)) => {
                        self.bind(pass, Slot::Clouds, first);
                        let group = STOCK_GROUP;
                        parts
                            .clouds
                            .draw_pack(pass, &PackClouds { pipelines, group });
                    }
                    None => parts.clouds.draw(pass),
                }
                Section::Clouds
            }
            Step::Particles => {
                match look {
                    Some(look) => {
                        self.bind(pass, Slot::Particles, first);
                        let look = PackParticles {
                            pipeline: &look.pipelines[0],
                            group: STOCK_GROUP,
                            textures: &look.groups,
                            textures_group: TEXTURES_GROUP,
                        };
                        parts.particles.draw_pack(pass, &look);
                    }
                    None => parts.particles.draw(pass),
                }
                Section::Particles
            }
            Step::Beams => {
                parts.tiles.draw_beams(pass);
                Section::Particles
            }
            Step::Hand => {
                if let Some((_, pipelines)) = &self.hand {
                    self.bind(pass, Slot::Hand, first);
                    let group = STOCK_GROUP;
                    let look = PackEntities { pipelines, group };
                    parts.entities.draw_pack_hand(pass, &look);
                }
                Section::Hand
            }
            Step::HandExtras => {
                if self.hand.is_some() {
                    parts.entities.draw_hand_extras(pass);
                } else {
                    parts.entities.draw_hand(pass);
                }
                parts.entities_v774.draw_hand(pass);
                parts.water_overlay.draw(pass);
                parts.screen_overlay.draw(pass);
                Section::Hand
            }
        };
        parts.timer.mark(pass, section);
    }

    fn sky(&self, pass: &mut wgpu::RenderPass<'_>, sky: &SkyRenderer, part: SkyPart, look: &Look) {
        let group = look.groups.get(usize::from(part == SkyPart::Moon));
        let slot = match part {
            SkyPart::Base | SkyPart::Layers => Slot::Sky,
            SkyPart::Stars => Slot::Stars,
            SkyPart::Sun => Slot::Sun,
            SkyPart::Moon => Slot::Moon,
        };
        self.bind(pass, slot, group);
        sky.bind_pack(pass, STOCK_GROUP);
        match part {
            SkyPart::Base => {
                pass.set_pipeline(&look.pipelines[0]);
                sky.draw_pack_planes(pass);
                self.bind(pass, Slot::Sunset, group);
                // The planes have vertices of their own.
                sky.bind_pack(pass, STOCK_GROUP);
                pass.set_pipeline(&look.pipelines[1]);
                sky.draw_pack_glow(pass);
            }
            SkyPart::Stars => {
                pass.set_pipeline(&look.pipelines[2]);
                sky.draw_pack_part(part, pass);
            }
            SkyPart::Sun | SkyPart::Moon => {
                pass.set_pipeline(&look.pipelines[0]);
                sky.draw_pack_part(part, pass);
            }
            SkyPart::Layers => {}
        }
    }

    /// The composites and `final`.
    pub fn draw(&self, encoder: &mut wgpu::CommandEncoder, output: &wgpu::TextureView) {
        let screen = &self.globals_groups[Slot::Screen as usize];
        let mut dirty = self.mip_dirty;
        self.fullscreen(encoder, &mut dirty, &self.composites, &self.plan.composites);
        if let Some(last) = &self.last {
            let reads = color_reads(&last.textures.reads, true);
            self.make_mips(encoder, &mut dirty, reads, &self.plan.last);
        }
        match (&self.last, &self.bridge.last_group) {
            (Some(last), _) => {
                if let Some(group) = &last.group {
                    fill(
                        encoder,
                        output,
                        &last.pipeline,
                        &[screen, group],
                        CLEAR_BLACK,
                    );
                }
            }
            (None, Some(group)) => {
                fill(encoder, output, &self.bridge.show, &[group], CLEAR_BLACK);
            }
            (None, None) => {}
        }
        for n in &self.plan.carry {
            if let Some([main, alt]) = &self.targets.colors[*n] {
                copy(encoder, alt, main, self.targets.size);
            }
        }
    }
}

/// Runs fullscreen programs that take turns with the copies in `targets`.
fn run_fullscreen<const N: usize>(
    encoder: &mut wgpu::CommandEncoder,
    programs: &[Fullscreen],
    turns: &[Turn<N>],
    targets: &[Option<[wgpu::TextureView; 2]>; N],
    globals: &wgpu::BindGroup,
) {
    for (program, turn) in programs.iter().zip(turns) {
        let Some(group) = &program.group else {
            continue;
        };
        let writes = turn.writes.iter().map(|(n, copy)| {
            let copies = targets[*n].as_ref()?;
            Some(color_attachment(&copies[*copy], wgpu::LoadOp::Load))
        });
        let views: Vec<_> = writes.collect();
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("glsl pack fullscreen"),
            color_attachments: &views,
            ..Default::default()
        });
        pass.set_pipeline(&program.pipeline);
        pass.set_bind_group(GLOBALS_GROUP, globals, &[]);
        pass.set_bind_group(TEXTURES_GROUP, group, &[]);
        pass.draw(0..3, 0..1);
    }
}

const CLEAR_BLACK: wgpu::LoadOp<wgpu::Color> = wgpu::LoadOp::Clear(wgpu::Color::BLACK);

fn color_attachment(
    view: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
) -> wgpu::RenderPassColorAttachment<'_> {
    wgpu::RenderPassColorAttachment {
        view,
        depth_slice: None,
        resolve_target: None,
        ops: wgpu::Operations {
            load,
            store: wgpu::StoreOp::Store,
        },
    }
}

fn depth_attachment(
    view: &wgpu::TextureView,
    clear: bool,
) -> wgpu::RenderPassDepthStencilAttachment<'_> {
    wgpu::RenderPassDepthStencilAttachment {
        view,
        depth_ops: Some(wgpu::Operations {
            load: if clear {
                wgpu::LoadOp::Clear(1.0)
            } else {
                wgpu::LoadOp::Load
            },
            store: wgpu::StoreOp::Store,
        }),
        stencil_ops: None,
    }
}

/// Draws one triangle over all of `view`.
fn fill(
    encoder: &mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    pipeline: &wgpu::RenderPipeline,
    groups: &[&wgpu::BindGroup],
    load: wgpu::LoadOp<wgpu::Color>,
) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("glsl pack"),
        color_attachments: &[Some(color_attachment(view, load))],
        ..Default::default()
    });
    pass.set_pipeline(pipeline);
    for (index, group) in (0..).zip(groups) {
        pass.set_bind_group(index, *group, &[]);
    }
    pass.draw(0..3, 0..1);
}

#[cfg(test)]
pub(crate) mod fixtures {
    use std::path::Path;

    use mako_shaderpack::{CompiledPack, Properties};

    use super::*;

    /// Not code that runs; only what [`Plan`] looks at.
    pub fn program(program: Program, draws: &[u8], textures: &[u32]) -> CompiledProgram {
        CompiledProgram {
            program,
            vertex_wgsl: String::new(),
            fragment_wgsl: String::new(),
            draw_buffers: draws.to_vec(),
            outputs: (0..draws.len() as u8).collect(),
            vertex_inputs: Vec::new(),
            textures: textures.to_vec(),
            comparisons: Vec::new(),
            custom_textures: BTreeMap::new(),
            warnings: Vec::new(),
        }
    }

    pub fn pack(programs: Vec<CompiledProgram>) -> CompiledPack {
        CompiledPack {
            name: "test".into(),
            programs,
            buffers: Default::default(),
            mipmap_enabled: Default::default(),
            shadow: ShadowConfig::default(),
            properties: Properties::default(),
            block_ids: BlockIds::default(),
            custom_textures: Vec::new(),
            noise_resolution: mako_shaderpack::layout::DEFAULT_NOISE_RESOLUTION,
        }
    }

    /// The size of the noise and of the pack's pictures, and the views of the block atlas and its companions that
    /// the terrain got.
    pub fn check_images(
        glsl: &GlslPipeline,
        noise: Option<u32>,
        pictures: &[(u32, u32)],
        companions: [bool; 2],
    ) {
        let side = glsl.images.noise.as_ref().map(|n| n.texture().width());
        assert_eq!(side, noise);
        let sizes = glsl.images.pictures.iter().map(|view| view.texture());
        let sizes: Vec<_> = sizes.map(|t| (t.width(), t.height())).collect();
        assert_eq!(sizes, pictures);
        let sources = glsl.sources.as_ref();
        let views = sources.map(|s| [&s.normals, &s.specular]);
        let views = views.map(|views| views.map(Option::as_ref));
        assert_eq!(views.map(|v| v.map(|v| v.is_some())), Some(companions));
        for view in views.into_iter().flatten().flatten() {
            assert_eq!(view.texture().format(), wgpu::TextureFormat::Rgba8Unorm);
        }
    }

    /// For a pack whose terrain draws to the buffers 0, 2 and 4, with `deferred`, `composite` and `composite1` that
    /// read `texture`, `colortex4` and both depths, but do not draw to `colortex4`.
    pub fn check_opaque_data(glsl: &GlslPipeline) -> Result<(), String> {
        let terrain = glsl.target(Step::Terrain(OPAQUE, false));
        assert_eq!(terrain.buffers, [0, 2, 4]);
        assert!(terrain.stage == Stage::Early && !terrain.work);
        assert_eq!(glsl.plan.depths, [true, true, false]);
        let [Some(all), Some(solid), None] = &glsl.targets.depths else {
            return Err("not the depth textures that are read".into());
        };
        assert_ne!(all, solid);
        let size = solid.texture().size();
        assert_eq!((size.width, size.height), glsl.targets.size);

        let copies = |n: usize| glsl.targets.colors[n].as_ref().ok_or("no such colortex");
        let drawn = &copies(4)?[glsl.plan.early[4]];
        let first = copies(0)?;
        let turns = glsl.plan.deferred.iter().chain(&glsl.plan.composites);
        let turns: Vec<_> = turns.collect();
        assert_eq!(turns.len(), 3);
        for turn in &turns {
            assert!(turn.writes.iter().all(|(buffer, _)| *buffer != 4));
            let reading = glsl.screen_reading(&turn.fronts, Default::default());
            let view = |binding| glsl.view(binding, &reading);
            assert_eq!(view(DEPTHTEX0_BINDING), all);
            assert_eq!(view(DEPTHTEX0_BINDING + 1), solid);
            assert_eq!(view(colortex_binding(4).ok_or("no binding")?), drawn);
            assert_eq!(view(TEXTURE_BINDING), &first[turn.fronts[0]]);
            assert_ne!(view(TEXTURE_BINDING), &glsl.images.white);
        }
        // `deferred` draws to colortex0, so what comes after it reads the other copy.
        assert_ne!(first[0], first[1]);
        let fronts: Vec<_> = turns.iter().map(|turn| turn.fronts[0]).collect();
        assert_eq!(fronts, [0, 1, 1]);
        Ok(())
    }

    /// For a pack whose `gbuffers_block` draws to the buffers 0 and 5.
    pub fn check_block_entities(glsl: &GlslPipeline) {
        let target = glsl.target(Step::BlockEntities);
        assert_eq!(target.buffers, [0, 5]);
        assert!(target.stage == Stage::Early && !target.work);
        assert!(glsl.targets.colors[5].is_some());
        assert_eq!(glsl.looks().count(), 13);
    }

    /// For a pack whose programs for cracks, weather and particles draw to buffer 0 and to one of their own: 5, 6
    /// and 7. `weather` is whether it wants any.
    pub fn check_special(glsl: &GlslPipeline, weather: bool) {
        assert_eq!(glsl.shows_weather, weather);
        for (step, own, stage, sources, there) in [
            (Step::Cracks, 5, Stage::Early, &[Source::Cracks][..], true),
            (
                Step::Weather,
                6,
                Stage::Late,
                &[Source::Rain, Source::Snow],
                weather,
            ),
            (Step::Particles, 7, Stage::Late, &PARTICLE_SOURCES, true),
        ] {
            let look = glsl.look(step);
            assert_eq!(look.is_some(), there, "{step:?}");
            let Some(look) = look else {
                continue;
            };
            let target = glsl.target(step);
            assert_eq!(target.buffers, [0, own]);
            assert!(target.stage == stage && !target.work);
            assert_eq!(look.sources, sources);
            assert_eq!(look.groups.len(), sources.len());
        }
    }

    /// The pipeline states of cracks, weather and particles, for any layout.
    pub fn check_special_shapes(stock: &wgpu::BindGroupLayout) {
        let light = Light::new(&PackProperties::default());
        let shape = |adapter| Shape::new(adapter, stock, &[], light);
        let alpha = wgpu::BlendState::ALPHA_BLENDING;
        let (list, strip) = (
            wgpu::PrimitiveTopology::TriangleList,
            wgpu::PrimitiveTopology::TriangleStrip,
        );
        let none = wgpu::DepthBiasState::default();
        for (name, shape, blend, bias, topology, limit) in [
            (
                "gbuffers_damagedblock",
                shape(Adapter::Crack).cracks(),
                CRACK_BLEND,
                CRACK_BIAS,
                list,
                ALPHA_TEST,
            ),
            (
                "gbuffers_weather",
                shape(Adapter::Rain).weather(),
                alpha,
                none,
                list,
                ALPHA_TEST,
            ),
            (
                "gbuffers_particles",
                shape(Adapter::Particle).particles(),
                alpha,
                none,
                strip,
                PARTICLE_ALPHA_TEST,
            ),
        ] {
            let depth = shape.depth(Program::Gbuffers(name));
            assert_eq!(depth.format, DEPTH_FORMAT);
            assert_eq!(depth.depth_write_enabled, Some(false), "{name}");
            assert_eq!(depth.depth_compare, Some(wgpu::CompareFunction::LessEqual));
            assert_eq!(depth.bias, bias, "{name}");
            assert_eq!(shape.blend, Some(blend), "{name}");
            assert_eq!(shape.topology, topology, "{name}");
            assert_eq!(shape.extras.alpha_test, Some(limit), "{name}");
            assert!(shape.color && !shape.cull);
        }
    }

    /// How entities are drawn to the shadow map.
    pub fn check_entity_caster(stock: &wgpu::BindGroupLayout) {
        let vertices = [Some(ENTITY_VERTICES), Some(ENTITY_PACK_VERTICES)];
        let light = Light::new(&PackProperties::default());
        let shape = Shape::new(Adapter::Entity, stock, &vertices, light).caster();
        assert!(!shape.cull);
        let depth = shape.depth(Program::Shadow);
        assert_eq!(depth.format, SHADOW_DEPTH_FORMAT);
        assert_eq!(depth.depth_write_enabled, Some(true));
        assert_eq!(depth.depth_compare, Some(wgpu::CompareFunction::LessEqual));
    }

    /// Writes the files of a pack to a folder of its own and loads it as the game does.
    pub fn load(name: &str, files: &[(&str, &str)]) -> Result<Arc<ProgramSet>, String> {
        let files: Vec<_> = files
            .iter()
            .map(|(n, text)| (*n, text.as_bytes()))
            .collect();
        load_bytes(name, &files)
    }

    /// The same for a pack that is not only text.
    pub fn load_bytes(name: &str, files: &[(&str, &[u8])]) -> Result<Arc<ProgramSet>, String> {
        // Tests run in parallel and several load packs of the same name.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let call = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let process = std::process::id();
        let dir = std::env::temp_dir().join(format!("mako-glsl-{process}-{call}-{name}"));
        let shaders = dir.join(name).join("shaders");
        std::fs::create_dir_all(&shaders).map_err(|error| error.to_string())?;
        for (file, text) in files {
            let path = shaders.join(file);
            let folder = path.parent().unwrap_or(&shaders);
            std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
            std::fs::write(&path, text).map_err(|error| error.to_string())?;
        }
        let loaded = load_from(&dir, name);
        std::fs::remove_dir_all(&dir).map_err(|error| error.to_string())?;
        loaded
    }

    pub fn load_from(dir: &Path, name: &str) -> Result<Arc<ProgramSet>, String> {
        crate::shader_pack::load(dir, name)
            .map(Arc::new)
            .map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_get_the_ids_of_the_pack() -> Result<(), String> {
        let final_pass = (
            "final.fsh",
            "#version 120\nvoid main() { gl_FragColor = vec4(1.0); }",
        );
        let ids = "block.500=minecraft:wool:14 oak:thing\nblock.31=wool grass\nblock.7=8:3";
        let set = fixtures::load("ids", &[final_pass, ("block.properties", ids)])?;
        let pack = set.glsl.as_ref().ok_or("not a GLSL pack")?;
        let table = entity_table(&pack.block_ids);
        let entity = |id: usize, meta: usize| {
            let value = table[(id << 4) | meta];
            (value >> 4, value & 15)
        };
        assert_eq!(entity(35, 14), (500, 14));
        assert_eq!(entity(35, 3), (31, 3));
        assert_eq!(entity(2, 0), (31, 0));
        assert_eq!(entity(8, 3), (7, 3));
        assert_eq!(entity(8, 2), (8, 2));
        assert_eq!(entity(1, 0), (1, 0));
        Ok(())
    }

    #[test]
    fn the_depth_of_the_solid_world_is_kept_once_before_the_water() {
        for early in [false, true] {
            assert!(kept_depths(Moment::Solid, early).contains(&1));
            for later in [Moment::Water, Moment::World] {
                assert!(!kept_depths(later, early).contains(&1));
            }
            assert!(kept_depths(Moment::World, early).contains(&0));
        }
        // `deferred` reads all of them before the translucent world is there.
        assert_eq!(kept_depths(Moment::Solid, true), [0, 1, 2]);
    }

    #[test]
    fn block_entities_have_a_program_or_the_closest_one() {
        let chain = [
            "gbuffers_block",
            "gbuffers_terrain",
            "gbuffers_textured_lit",
            "gbuffers_textured",
            "gbuffers_basic",
        ];
        for first in 0..=chain.len() {
            let names = chain.iter().copied().skip(first);
            let programs = names.map(|name| fixtures::program(Program::Gbuffers(name), &[0], &[]));
            let pack = fixtures::pack(programs.collect());
            let found = pack.gbuffers("gbuffers_block");
            let found = found.map(|program| program.program.name());
            assert_eq!(found, chain.get(first).copied());
        }
    }

    #[test]
    fn weather_and_particles_are_translucent_and_cracks_are_not() {
        let all = Present {
            cracks: true,
            weather: true,
            lightning: true,
            clouds: true,
            particles: true,
            beams: true,
        };
        let solid = [
            Step::Entities,
            Step::BlockEntities,
            Step::Things,
            Step::Cracks,
            Step::Outline,
        ];
        assert_eq!(all.solid(), solid);
        let water = Step::Terrain(TRANSLUCENT, false);
        let expected = [water, Step::WaterDepth, Step::Weather, Step::Lightning];
        assert_eq!(all.water(true), expected);
        assert_eq!(all.late(), [Step::Clouds, Step::Particles, Step::Beams]);
        let nothing = Present::default();
        assert!(!nothing.solid().contains(&Step::Cracks));
        assert_eq!(nothing.water(false), [water]);
        assert!(nothing.late().is_empty());
    }

    #[test]
    fn blob_shadows_make_way_for_those_of_the_pack() {
        for (entity_shadow, has_shadow_program, expected) in [
            (None, true, false),
            (None, false, true),
            (Some(true), true, true),
            (Some(true), false, true),
            (Some(false), true, false),
            (Some(false), false, false),
        ] {
            let properties = PackProperties {
                entity_shadow,
                ..PackProperties::default()
            };
            assert_eq!(
                draws_blob_shadows(Some((&properties, has_shadow_program))),
                expected,
                "{entity_shadow:?} {has_shadow_program}"
            );
        }
        // Without a pack.
        assert!(draws_blob_shadows(None));
    }

    #[test]
    fn the_noise_is_not_all_the_same() {
        let made = noise(16);
        assert_eq!(made.len(), 16 * 16 * 4);
        assert_ne!(made[..4], made[4..8]);
    }
}
