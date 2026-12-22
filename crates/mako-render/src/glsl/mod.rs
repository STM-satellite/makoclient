//! Runs OptiFine shader packs that `mako-shaderpack` translated.
//!
//! The pack's `gbuffers_*` programs draw Mako's own vertices into the `colortex` textures; what a pack has no
//! program for is drawn as always, to `colortex0`. Then come its `composite` programs and `final`. The bind
//! groups here have nothing in common with those of WGSL packs, which `shader_pipeline.rs` runs.

mod targets;
mod uniforms;
mod wgsl;

use std::borrow::Cow;
use std::num::NonZeroU64;
use std::sync::Arc;

use mako_mods::shader_pack::{GlslPack, ProgramSet};
use mako_shaderpack::layout::{
    COLORTEX_COUNT, COLORTEX0_BINDING, DEPTHTEX_COUNT, DEPTHTEX0_BINDING, FRAGMENT_ENTRY,
    GLOBALS_BINDING, GLOBALS_GROUP, GLOBALS_SIZE, LIGHTMAP_BINDING, LINEAR_SAMPLER_BINDING,
    MakoPackGlobals, NEAREST_SAMPLER_BINDING, NOISETEX_BINDING, TEXTURE_BINDING, TEXTURES_GROUP,
    VERTEX_ENTRY, vertex,
};
use mako_shaderpack::{BlockIds, CompiledProgram, Program};

use crate::boxes::BoxRenderer;
use crate::clouds::{CLOUD_VERTICES, CloudRenderer, PackClouds};
use crate::crack::CrackRenderer;
use crate::daylight::Lighting;
use crate::entities::{ENTITY_NORMALS, ENTITY_VERTICES, EntityRenderer, PackEntities};
use crate::gpu_timing::{GpuTimer, Readback, Section};
use crate::outline::OutlineRenderer;
use crate::particles::ParticleRenderer;
use crate::queue_gate::GatedQueue;
use crate::screen_overlay::ScreenOverlay;
use crate::shadows::ShadowRenderer;
use crate::sky::{SKY_VERTICES, SkyPart, SkyRenderer};
use crate::tiles::TileRenderer;
use crate::v774::EntitiesV774;
use crate::vertex::PackedVertex;
use crate::water_overlay::WaterOverlay;
use crate::weather::WeatherRenderer;
use crate::world_renderer::{EntityTable, PackTerrain, SECTION_ID_LAYOUT, WorldRenderer};

use targets::{Buffer, DEPTH_FORMAT, Plan, Targets, Work, attachments, copy, texture};
pub(crate) use uniforms::GlslFrame;
pub use uniforms::ShaderPlayer;
use uniforms::{History, SPACES, Space};
use wgsl::{Adapter, Extras};

/// For `lightmap` and `noisetex`; see `wgsl.rs`. Not part of the layout translated programs know.
const SMOOTH_SAMPLER_BINDING: u32 = 16;
const REPEAT_SAMPLER_BINDING: u32 = 17;
/// Where the pipelines have the bind group of the renderer whose vertices they draw.
const STOCK_GROUP: u32 = 2;
const GLOBALS_STRIDE: u64 = 1024;
const _: () = assert!(GLOBALS_SIZE <= GLOBALS_STRIDE);
const LIGHTMAP_SIZE: usize = 16;
const NOISE_SIZE: u32 = 256;
const BLOCK_STATES: usize = 1 << 16;
/// The second layer of a face lies on the first one.
const OVERLAY_BIAS: wgpu::DepthBiasState = wgpu::DepthBiasState {
    constant: -1,
    slope_scale: -1.0,
    clamp: 0.0,
};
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
}

/// What `texture` can be.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Sources {
    pub atlas: wgpu::TextureView,
    pub sheet: wgpu::TextureView,
    pub sun: wgpu::TextureView,
    pub moon: wgpu::TextureView,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    White,
    Atlas,
    Sheet,
    Sun,
    Moon,
}

struct Layouts {
    globals: wgpu::BindGroupLayout,
    textures: wgpu::BindGroupLayout,
}

impl Layouts {
    fn new(device: &wgpu::Device) -> Self {
        let visibility = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let globals = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("glsl pack globals"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: GLOBALS_BINDING,
                visibility,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: NonZeroU64::new(GLOBALS_SIZE),
                },
                count: None,
            }],
        });
        let texture = |binding, filterable| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let sampler = |binding, kind| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Sampler(kind),
            count: None,
        };
        let mut entries: Vec<_> = (COLORTEX0_BINDING..COLORTEX0_BINDING + COLORTEX_COUNT)
            .map(|binding| texture(binding, true))
            .collect();
        // Depth is read as an unfilterable float, not as a depth texture.
        let depths = DEPTHTEX0_BINDING..DEPTHTEX0_BINDING + DEPTHTEX_COUNT;
        entries.extend(depths.map(|binding| texture(binding, false)));
        entries.extend([
            texture(TEXTURE_BINDING, true),
            texture(LIGHTMAP_BINDING, true),
            texture(NOISETEX_BINDING, true),
            sampler(LINEAR_SAMPLER_BINDING, wgpu::SamplerBindingType::Filtering),
            sampler(
                NEAREST_SAMPLER_BINDING,
                wgpu::SamplerBindingType::NonFiltering,
            ),
            sampler(SMOOTH_SAMPLER_BINDING, wgpu::SamplerBindingType::Filtering),
            sampler(REPEAT_SAMPLER_BINDING, wgpu::SamplerBindingType::Filtering),
        ]);
        let textures = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("glsl pack textures"),
            entries: &entries,
        });
        Self { globals, textures }
    }

    fn pipeline(
        &self,
        device: &wgpu::Device,
        stock: Option<&wgpu::BindGroupLayout>,
    ) -> wgpu::PipelineLayout {
        let groups = [Some(&self.globals), Some(&self.textures), stock];
        let used = if stock.is_some() { 3 } else { 2 };
        device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("glsl pack"),
            bind_group_layouts: &groups[..used],
            immediate_size: 0,
        })
    }
}

struct Samplers {
    /// Keeps the pixels of the atlas sharp, but goes smoothly from one mip level to the next.
    atlas: wgpu::Sampler,
    linear: wgpu::Sampler,
    nearest: wgpu::Sampler,
    repeat: wgpu::Sampler,
}

impl Samplers {
    fn new(device: &wgpu::Device) -> Self {
        use wgpu::{AddressMode, FilterMode, MipmapFilterMode};
        let make = |filter, mipmap_filter, address| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("glsl pack"),
                address_mode_u: address,
                address_mode_v: address,
                mag_filter: filter,
                min_filter: filter,
                mipmap_filter,
                ..Default::default()
            })
        };
        let (near, far) = (FilterMode::Nearest, MipmapFilterMode::Nearest);
        let edge = AddressMode::ClampToEdge;
        Self {
            atlas: make(near, MipmapFilterMode::Linear, edge),
            linear: make(FilterMode::Linear, far, edge),
            nearest: make(near, far, edge),
            repeat: make(FilterMode::Linear, far, AddressMode::Repeat),
        }
    }
}

/// A `gbuffers_*` program with everything it needs to draw.
struct Look {
    pipelines: Vec<wgpu::RenderPipeline>,
    /// The `colortex` of each attachment.
    buffers: Vec<usize>,
    entities: bool,
    sources: &'static [Source],
    /// One for each of `sources`.
    groups: Vec<wgpu::BindGroup>,
}

/// How to draw one kind of vertices.
#[derive(Clone, Copy)]
struct Shape<'a> {
    extras: Extras,
    stock: &'a wgpu::BindGroupLayout,
    vertices: &'a [Option<wgpu::VertexBufferLayout<'a>>],
    cull: bool,
    blend: Option<wgpu::BlendState>,
    depth_write: bool,
    bias: wgpu::DepthBiasState,
    /// Whether to write color and not only depth.
    color: bool,
}

struct Builder<'a> {
    device: &'a wgpu::Device,
    layouts: &'a Layouts,
    plan: &'a Plan,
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

    /// The attachments of `program`. What it does not write has to have an empty write mask.
    fn attachments(
        &self,
        program: &CompiledProgram,
        blend: Option<wgpu::BlendState>,
        color: bool,
    ) -> Result<Vec<Option<wgpu::ColorTargetState>>, String> {
        let buffers = attachments(program)?;
        let states = buffers.into_iter().enumerate().map(|(at, buffer)| {
            let buffer: Buffer = self.plan.buffers[buffer]?;
            let written = program.outputs.iter().any(|out| usize::from(*out) == at);
            Some(wgpu::ColorTargetState {
                format: buffer.format,
                blend: blend.filter(|_| written),
                write_mask: if written && color {
                    buffer.write_mask()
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
        sources: &'static [Source],
        shapes: &[Shape<'_>],
    ) -> Result<Look, String> {
        let mut pipelines = Vec::with_capacity(shapes.len());
        for shape in shapes {
            pipelines.push(self.shape(program, shape)?);
        }
        Ok(Look {
            pipelines,
            buffers: attachments(program)?,
            entities: wgsl::reads_entity(program),
            sources,
            groups: Vec::new(),
        })
    }

    fn shape(
        &self,
        program: &CompiledProgram,
        shape: &Shape<'_>,
    ) -> Result<wgpu::RenderPipeline, String> {
        let targets = self.attachments(program, shape.blend, shape.color)?;
        self.pipeline(
            program,
            shape.extras,
            &targets,
            Some(shape),
            wgpu::PrimitiveState {
                cull_mode: shape.cull.then_some(wgpu::Face::Back),
                ..Default::default()
            },
        )
    }

    fn fullscreen(
        &self,
        program: &CompiledProgram,
        targets: &[Option<wgpu::ColorTargetState>],
    ) -> Result<wgpu::RenderPipeline, String> {
        let extras = Extras {
            adapter: Adapter::Fullscreen,
            alpha_test: false,
            one_sided: false,
        };
        self.pipeline(program, extras, targets, None, Default::default())
    }

    fn pipeline(
        &self,
        program: &CompiledProgram,
        extras: Extras,
        targets: &[Option<wgpu::ColorTargetState>],
        shape: Option<&Shape<'_>>,
        primitive: wgpu::PrimitiveState,
    ) -> Result<wgpu::RenderPipeline, String> {
        let name = program.program.name();
        let (vertex, fragment) =
            wgsl::modules(program, extras).map_err(|error| format!("{name}: {error}"))?;
        catch(self.device, name, || {
            let vertex = self.module(name, vertex);
            let fragment = self.module(name, fragment);
            let layout = self
                .layouts
                .pipeline(self.device, shape.map(|shape| shape.stock));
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
                    depth_stencil: shape.map(|shape| wgpu::DepthStencilState {
                        format: DEPTH_FORMAT,
                        depth_write_enabled: Some(shape.depth_write),
                        depth_compare: Some(wgpu::CompareFunction::LessEqual),
                        stencil: Default::default(),
                        bias: shape.bias,
                    }),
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
                back: back.map(|buffer| make("fs_return", buffer.format, buffer.write_mask())),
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
    /// Stands in for a `depthtex` nothing reads: nothing there up to the far plane.
    far: wgpu::TextureView,
    lightmap: wgpu::TextureView,
    noise: Option<wgpu::TextureView>,
}

fn write_image(queue: &GatedQueue, view: &wgpu::TextureView, side: u32, rgba: &[u8]) {
    queue.write_texture(
        view.texture().as_image_copy(),
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(side * 4),
            rows_per_image: Some(side),
        },
        wgpu::Extent3d {
            width: side,
            height: side,
            depth_or_array_layers: 1,
        },
    );
}

/// The same noise in every session.
fn noise() -> Vec<u8> {
    let mut state = 0x9E37_79B9_u32;
    let texels = (NOISE_SIZE * NOISE_SIZE) as usize;
    let mut out = Vec::with_capacity(texels * 4);
    for _ in 0..texels {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        out.extend_from_slice(&state.wrapping_mul(0x2C1B_3C6D).to_be_bytes());
    }
    out
}

/// Block light goes to the right and sky light down, 0 to 15.
fn lightmap(lighting: &Lighting) -> Vec<u8> {
    let mut out = Vec::with_capacity(LIGHTMAP_SIZE * LIGHTMAP_SIZE * 4);
    for sky in 0..LIGHTMAP_SIZE as u8 {
        for block in 0..LIGHTMAP_SIZE as u8 {
            let color = lighting.light(sky, block);
            out.extend(color.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8));
            out.push(255);
        }
    }
    out
}

impl Images {
    fn new(device: &wgpu::Device, queue: &GatedQueue, with_noise: bool) -> Self {
        let rgba = wgpu::TextureFormat::Rgba8Unorm;
        let filled = wgpu::TextureUsages::COPY_DST;
        let make = |label, side| texture(device, label, (side, side), rgba, filled);
        let white = make("white", 1);
        write_image(queue, &white, 1, &[255; 4]);
        let blank = make("blank", 1);
        write_image(queue, &blank, 1, &[0; 4]);
        let noise = with_noise.then(|| {
            let view = make("noisetex", NOISE_SIZE);
            write_image(queue, &view, NOISE_SIZE, &noise());
            view
        });
        let drawn = wgpu::TextureUsages::RENDER_ATTACHMENT;
        Self {
            white,
            blank,
            far: texture(device, "far depth", (1, 1), DEPTH_FORMAT, drawn),
            lightmap: make("lightmap", LIGHTMAP_SIZE as u32),
            noise,
        }
    }
}

/// The renderers whose vertices the pack draws, and those it leaves alone.
pub(crate) struct Parts<'a> {
    pub world: &'a mut WorldRenderer,
    pub sky: &'a SkyRenderer,
    pub boxes: &'a BoxRenderer,
    /// `None` if they are turned off.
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
    /// The second layer of grass sides, which only packs get on its own.
    Overlay(bool),
    Sky(SkyPart),
    Entities,
    /// What stands in the world and has no program: boxes, shadows, name tags, chests, cracks, the outline.
    Things,
    Weather,
    Clouds,
    Particles,
    Hand,
    HandExtras,
}

/// Where a step draws to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Target<'a> {
    buffers: &'a [usize],
    /// Not `colortex0` itself, but the stand-in for it in the format of the scene.
    work: bool,
}

struct Fullscreen {
    pipeline: wgpu::RenderPipeline,
    group: Option<wgpu::BindGroup>,
}

pub(crate) struct GlslPipeline {
    programs: Arc<ProgramSet>,
    scene_format: wgpu::TextureFormat,
    layouts: Layouts,
    samplers: Samplers,
    images: Images,
    globals: wgpu::Buffer,
    /// One for each of [`SPACES`].
    globals_groups: Vec<wgpu::BindGroup>,
    plan: Plan,
    targets: Targets,
    bridge: Bridge,
    /// Opaque, cutout and translucent.
    terrain: [Option<Look>; 3],
    sky_basic: Option<Look>,
    sky_textured: Option<Look>,
    /// Their pipelines are the depth and the color one without culling, then with it.
    clouds: Option<(Look, [[wgpu::RenderPipeline; 2]; 2])>,
    entities: Option<(Look, [wgpu::RenderPipeline; 2])>,
    hand: Option<(Look, [wgpu::RenderPipeline; 2])>,
    composites: Vec<Fullscreen>,
    last: Option<Fullscreen>,
    sources: Option<Sources>,
    light: Vec<u8>,
    history: History,
    /// Nothing was drawn to the targets yet.
    fresh: bool,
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
        let clouds = pack.gbuffers("gbuffers_clouds");
        let entities = pack.gbuffers("gbuffers_entities");
        let hand = pack.gbuffers("gbuffers_hand");
        let used: Vec<&CompiledProgram> = [
            solid,
            cutout,
            water,
            sky_basic,
            sky_textured,
            clouds,
            entities,
            hand,
        ]
        .into_iter()
        .flatten()
        .collect();
        let packed_float = device
            .features()
            .contains(wgpu::Features::RG11B10UFLOAT_RENDERABLE);
        let plan = Plan::new(pack, &used, scene_format, packed_float)?;
        let (layouts, samplers) = catch(device, "layout", || {
            (Layouts::new(device), Samplers::new(device))
        })?;
        let builder = Builder {
            device,
            layouts: &layouts,
            plan: &plan,
            scene_format,
        };

        let blend = Some(wgpu::BlendState::ALPHA_BLENDING);
        let shape = |adapter, stock, vertices| Shape {
            extras: Extras {
                adapter,
                alpha_test: true,
                one_sided: false,
            },
            stock,
            vertices,
            cull: true,
            blend: None,
            depth_write: true,
            bias: Default::default(),
            color: true,
        };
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
                    solid.extras.alpha_test = false;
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
            builder
                .gbuffers(program, &[Source::Atlas], &shapes)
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
            shape.extras.alpha_test = false;
            shape.cull = false;
            shape.depth_write = false;
            shape.blend = blend;
            shape
        };
        let sky_basic = sky_basic
            .map(|program| {
                let shapes = [
                    sky(Adapter::SkyPlane, None),
                    sky(Adapter::SkyGlow, blend),
                    sky(Adapter::SkyStar, blend),
                ];
                builder.gbuffers(program, &[Source::White], &shapes)
            })
            .transpose()?;
        let additive = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::SrcAlpha,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::OVER,
        };
        let sky_textured = sky_textured
            .map(|program| {
                let shapes = [sky(Adapter::SkyBody, Some(additive))];
                builder.gbuffers(program, &[Source::Sun, Source::Moon], &shapes)
            })
            .transpose()?;

        let cloud_vertices = [Some(CLOUD_VERTICES)];
        let clouds = clouds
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
                let look = builder.gbuffers(program, &[Source::White], &shapes)?;
                let [depth, color, culled_depth, culled_color] =
                    pipelines(&look).ok_or("clouds: a pipeline is missing")?;
                Ok::<_, String>((look, [[depth, color], [culled_depth, culled_color]]))
            })
            .transpose()?;

        let entity_vertices = [Some(ENTITY_VERTICES), Some(ENTITY_NORMALS)];
        let entity = |program: Option<&CompiledProgram>| {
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
            let look = builder.gbuffers(program, &[Source::Sheet], &[solid, translucent])?;
            let made = pipelines(&look).ok_or("entities: a pipeline is missing")?;
            Ok::<_, String>(Some((look, made)))
        };
        let entities = entity(entities)?;
        let hand = entity(hand)?;

        let mut composites = Vec::new();
        for program in &pack.programs {
            if matches!(program.program, Program::Composite(_)) {
                let targets = builder.attachments(program, None, true)?;
                // Without attachments there is nothing a pass could draw.
                if targets.is_empty() {
                    return Err(format!("{}: draws to nothing", program.program.name()));
                }
                composites.push(Fullscreen {
                    pipeline: builder.fullscreen(program, &targets)?,
                    group: None,
                });
            }
        }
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
                let pipeline = builder.fullscreen(program, &[Some(screen)])?;
                Ok::<_, String>(Fullscreen {
                    pipeline,
                    group: None,
                })
            })
            .transpose()?;
        let bridge = builder.bridge()?;

        let reads_noise = used
            .iter()
            .copied()
            .chain(&pack.programs)
            .any(|program| program.textures.contains(&NOISETEX_BINDING));
        let (images, globals, globals_groups, targets) = catch(device, "targets", || {
            let globals = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("glsl pack globals"),
                size: SPACES.len() as u64 * GLOBALS_STRIDE,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let groups = (0..SPACES.len() as u64).map(|space| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("glsl pack globals"),
                    layout: &layouts.globals,
                    entries: &[wgpu::BindGroupEntry {
                        binding: GLOBALS_BINDING,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &globals,
                            offset: space * GLOBALS_STRIDE,
                            size: NonZeroU64::new(GLOBALS_SIZE),
                        }),
                    }],
                })
            });
            let groups: Vec<_> = groups.collect();
            let images = Images::new(device, queue, reads_noise);
            let targets = Targets::new(device, &plan, scene_format, size);
            (images, globals, groups, targets)
        })?;
        Ok(Self {
            programs: programs.clone(),
            scene_format,
            layouts,
            samplers,
            images,
            globals,
            globals_groups,
            plan,
            targets,
            bridge,
            terrain,
            sky_basic,
            sky_textured,
            clouds,
            entities,
            hand,
            composites,
            last,
            sources: None,
            light: Vec::new(),
            history: History::default(),
            fresh: true,
        })
    }

    pub fn runs(&self, programs: &Arc<ProgramSet>) -> bool {
        Arc::ptr_eq(&self.programs, programs)
    }

    pub fn resize(&mut self, device: &wgpu::Device, size: (u32, u32)) -> Result<(), String> {
        if self.targets.size != size {
            self.targets = catch(device, "targets", || {
                Targets::new(device, &self.plan, self.scene_format, size)
            })?;
            self.sources = None;
            self.fresh = true;
        }
        Ok(())
    }

    /// What `mc_Entity` is per block, if a terrain program reads it.
    pub fn entity_table(&self) -> Option<EntityTable> {
        let read = self.terrain.iter().flatten().any(|look| look.entities);
        let ids = self.programs.glsl.as_ref().filter(|_| read)?;
        Some(entity_table(&ids.block_ids))
    }

    /// Whether the pack draws entities or the hand.
    pub fn draws_entities(&self) -> bool {
        self.entities.is_some() || self.hand.is_some()
    }

    pub fn draws_sky(&self) -> bool {
        self.sky_basic.is_some()
    }

    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        frame: &GlslFrame<'_>,
        lighting: &Lighting,
        sources: Sources,
    ) {
        let globals = frame.globals(self.targets.size, &mut self.history);
        let mut bytes = vec![0; globals.len() * GLOBALS_STRIDE as usize];
        for (slot, globals) in bytes.chunks_mut(GLOBALS_STRIDE as usize).zip(&globals) {
            slot[..size_of::<MakoPackGlobals>()].copy_from_slice(bytemuck::bytes_of(globals));
        }
        queue.write_buffer(&self.globals, 0, &bytes);
        let light = lightmap(lighting);
        if light != self.light {
            write_image(queue, &self.images.lightmap, LIGHTMAP_SIZE as u32, &light);
            self.light = light;
        }
        if self.sources.as_ref() != Some(&sources) {
            self.bind_textures(device, &sources);
            self.sources = Some(sources);
        }
    }

    /// Group 1 for a program that reads the copies `fronts` and draws to `attached`.
    fn textures(
        &self,
        device: &wgpu::Device,
        fronts: &[usize],
        attached: &[usize],
        source: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
    ) -> wgpu::BindGroup {
        let images = &self.images;
        let view = |binding, view| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(view),
        };
        let sampled = |binding, sampler| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::Sampler(sampler),
        };
        let mut entries = Vec::new();
        for (n, (copies, front)) in self.targets.colors.iter().zip(fronts).enumerate() {
            let copies = copies.as_ref().filter(|_| !attached.contains(&n));
            let color = copies.map_or(&images.blank, |copies| &copies[*front]);
            entries.push(view(COLORTEX0_BINDING + n as u32, color));
        }
        for (n, depth) in self.targets.depths.iter().enumerate() {
            let depth = depth.as_ref().unwrap_or(&images.far);
            entries.push(view(DEPTHTEX0_BINDING + n as u32, depth));
        }
        entries.extend([
            view(TEXTURE_BINDING, source),
            view(LIGHTMAP_BINDING, &images.lightmap),
            view(
                NOISETEX_BINDING,
                images.noise.as_ref().unwrap_or(&images.blank),
            ),
            sampled(LINEAR_SAMPLER_BINDING, sampler),
            sampled(NEAREST_SAMPLER_BINDING, &self.samplers.nearest),
            sampled(SMOOTH_SAMPLER_BINDING, &self.samplers.linear),
            sampled(REPEAT_SAMPLER_BINDING, &self.samplers.repeat),
        ]);
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glsl pack textures"),
            layout: &self.layouts.textures,
            entries: &entries,
        })
    }

    fn bind_textures(&mut self, device: &wgpu::Device, sources: &Sources) {
        let groups = |look: &Look| -> Vec<_> {
            let made = look.sources.iter().map(|source| {
                let source = match source {
                    Source::White => &self.images.white,
                    Source::Atlas => &sources.atlas,
                    Source::Sheet => &sources.sheet,
                    Source::Sun => &sources.sun,
                    Source::Moon => &sources.moon,
                };
                let fronts = [0; targets::COLORS];
                let sampler = &self.samplers.atlas;
                self.textures(device, &fronts, &look.buffers, source, sampler)
            });
            made.collect()
        };
        let made: Vec<_> = self.looks().map(|look| look.map(groups)).collect();
        let fullscreen = |fronts: &[usize]| {
            let sampler = &self.samplers.linear;
            self.textures(device, fronts, &[], &self.images.white, sampler)
        };
        let turns = self.plan.composites.iter();
        let composites: Vec<_> = turns.map(|turn| fullscreen(&turn.fronts)).collect();
        let last = fullscreen(&self.plan.last.fronts);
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
            .map(|copies| bridge(&copies[self.plan.last.fronts[0]], blank));

        for (look, groups) in self.looks_mut().into_iter().zip(made) {
            if let (Some(look), Some(groups)) = (look, groups) {
                look.groups = groups;
            }
        }
        for (composite, group) in self.composites.iter_mut().zip(composites) {
            composite.group = Some(group);
        }
        if let Some(program) = &mut self.last {
            program.group = Some(last);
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
            self.hand.as_ref().map(|(look, _)| look),
        ]
        .into_iter()
    }

    fn looks_mut(&mut self) -> [Option<&mut Look>; 8] {
        let [opaque, cutout, translucent] = &mut self.terrain;
        [
            opaque.as_mut(),
            cutout.as_mut(),
            translucent.as_mut(),
            self.sky_basic.as_mut(),
            self.sky_textured.as_mut(),
            self.clouds.as_mut().map(|(look, _)| look),
            self.entities.as_mut().map(|(look, _)| look),
            self.hand.as_mut().map(|(look, _)| look),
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
            Step::Clouds => self.clouds.as_ref().map(|(look, _)| look),
            Step::Hand => self.hand.as_ref().map(|(look, _)| look),
            Step::Sky(SkyPart::Layers)
            | Step::Things
            | Step::Weather
            | Step::Particles
            | Step::HandExtras => None,
        }
    }

    fn target(&self, step: Step) -> Target<'_> {
        match self.look(step) {
            Some(look) => Target {
                buffers: &look.buffers,
                work: false,
            },
            None => Target {
                buffers: SCENE,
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
        let mut readback = None;
        let culls = parts.world.culls_this_frame();
        let late = parts.world.culls_on_gpu();
        let mut steps = vec![
            Step::Terrain(OPAQUE, false),
            Step::Overlay(false),
            Step::Terrain(CUTOUT, false),
        ];
        if culls && parts.world.cull_splits() {
            self.run(encoder, parts, depth, &steps, false);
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
        steps.extend([Step::Entities, Step::Things]);
        self.run(encoder, parts, depth, &steps, false);
        self.keep_depth(encoder, depth, 1);
        self.run(
            encoder,
            parts,
            depth,
            &[Step::Terrain(TRANSLUCENT, false)],
            false,
        );
        self.keep_depth(encoder, depth, 2);
        let mut steps = vec![Step::Weather];
        if parts.clouds.is_active() {
            steps.push(Step::Clouds);
        }
        steps.push(Step::Particles);
        self.run(encoder, parts, depth, &steps, false);
        self.keep_depth(encoder, depth, 0);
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
        self.run(encoder, parts, depth, &steps, true);
        readback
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

    fn keep_depth(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        depth: &wgpu::TextureView,
        into: usize,
    ) {
        if let Some(kept) = &self.targets.depths[into] {
            copy(encoder, depth, kept, self.targets.size);
        }
    }

    /// Draws `steps` with as few passes as their targets allow.
    fn run(
        &self,
        encoder: &mut wgpu::CommandEncoder,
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
            let work = self.targets.work.as_ref().filter(|_| target.work);
            if let Some(work) = work {
                self.lend(encoder, work);
            }
            let load = wgpu::LoadOp::Load;
            let views: Vec<_> = match work {
                Some(work) => vec![Some(color_attachment(&work.view, load))],
                None => target
                    .buffers
                    .iter()
                    .map(|n| self.targets.colors[*n].as_ref())
                    .map(|copies| copies.map(|copies| color_attachment(&copies[0], load)))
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
                self.take_back(encoder);
            }
        }
    }

    /// Gives Mako's own pipelines a `colortex0` they can draw to.
    fn lend(&self, encoder: &mut wgpu::CommandEncoder, work: &Work) {
        let (Some([color, _]), Some(group)) = (&self.targets.colors[0], &self.bridge.show_group)
        else {
            return;
        };
        copy(encoder, color, &work.before, self.targets.size);
        fill(
            encoder,
            &work.view,
            &self.bridge.show,
            &[group],
            CLEAR_BLACK,
        );
    }

    fn take_back(&self, encoder: &mut wgpu::CommandEncoder) {
        if let (Some([color, _]), Some(pipeline), Some(group)) = (
            &self.targets.colors[0],
            &self.bridge.back,
            &self.bridge.back_group,
        ) {
            fill(encoder, color, pipeline, &[group], wgpu::LoadOp::Load);
        }
    }

    fn bind(&self, pass: &mut wgpu::RenderPass<'_>, space: Space, group: Option<&wgpu::BindGroup>) {
        pass.set_bind_group(GLOBALS_GROUP, &self.globals_groups[space as usize], &[]);
        pass.set_bind_group(TEXTURES_GROUP, group, &[]);
    }

    fn step(&self, pass: &mut wgpu::RenderPass<'_>, parts: &Parts<'_>, step: Step) {
        let look = self.look(step);
        let first = look.and_then(|look| look.groups.first());
        let section = match step {
            Step::Terrain(kind, late) => {
                let look = look.map(|look| {
                    self.bind(pass, Space::World, first);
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
            Step::Overlay(late) => {
                if let Some(look) = look {
                    self.bind(pass, Space::World, first);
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
                    self.bind(pass, Space::World, first);
                    let group = STOCK_GROUP;
                    let look = PackEntities { pipelines, group };
                    parts.entities.draw_pack(pass, &look);
                }
                Section::Entities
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
                parts.timer.mark(pass, Section::Entities);
                parts.tiles.draw_opaque(pass);
                if let Some(cracks) = parts.cracks {
                    cracks.draw(pass);
                }
                parts.outline.draw(pass);
                Section::BlockEntities
            }
            Step::Weather => {
                parts.weather.draw(pass);
                Section::Weather
            }
            Step::Clouds => {
                match &self.clouds {
                    Some((_, pipelines)) => {
                        self.bind(pass, Space::Clouds, first);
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
                parts.particles.draw(pass);
                parts.tiles.draw_beams(pass);
                Section::Particles
            }
            Step::Hand => {
                if let Some((_, pipelines)) = &self.hand {
                    self.bind(pass, Space::Hand, first);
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
        let group = usize::from(part == SkyPart::Moon);
        self.bind(pass, Space::Sky, look.groups.get(group));
        sky.bind_pack(pass, STOCK_GROUP);
        match part {
            SkyPart::Base => {
                pass.set_pipeline(&look.pipelines[0]);
                sky.draw_pack_planes(pass);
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
        let screen = &self.globals_groups[Space::Screen as usize];
        for (composite, turn) in self.composites.iter().zip(&self.plan.composites) {
            let Some(group) = &composite.group else {
                continue;
            };
            let views: Vec<_> = turn
                .writes
                .iter()
                .map(|(n, copy)| {
                    let copies = self.targets.colors[*n].as_ref();
                    copies.map(|copies| color_attachment(&copies[*copy], wgpu::LoadOp::Load))
                })
                .collect();
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("glsl pack composite"),
                color_attachments: &views,
                ..Default::default()
            });
            pass.set_pipeline(&composite.pipeline);
            pass.set_bind_group(GLOBALS_GROUP, screen, &[]);
            pass.set_bind_group(TEXTURES_GROUP, group, &[]);
            pass.draw(0..3, 0..1);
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
            warnings: Vec::new(),
        }
    }

    pub fn pack(programs: Vec<CompiledProgram>) -> CompiledPack {
        CompiledPack {
            name: "test".into(),
            programs,
            buffers: Default::default(),
            properties: Properties::default(),
            block_ids: BlockIds::default(),
        }
    }

    /// Writes the files of a pack to a folder of its own and loads it as the game does.
    pub fn load(name: &str, files: &[(&str, &str)]) -> Result<Arc<ProgramSet>, String> {
        let dir = std::env::temp_dir().join(format!("mako-glsl-{}-{name}", std::process::id()));
        let shaders = dir.join(name).join("shaders");
        std::fs::create_dir_all(&shaders).map_err(|error| error.to_string())?;
        for (file, text) in files {
            std::fs::write(shaders.join(file), text).map_err(|error| error.to_string())?;
        }
        let loaded = load_from(&dir, name);
        std::fs::remove_dir_all(&dir).map_err(|error| error.to_string())?;
        loaded
    }

    pub fn load_from(dir: &Path, name: &str) -> Result<Arc<ProgramSet>, String> {
        mako_mods::shader_pack::load(dir, name)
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
    fn the_lightmap_has_block_light_to_the_right_and_sky_light_down() {
        let light = lightmap(&Lighting::FULL);
        let at = |block: usize, sky: usize| &light[(sky * LIGHTMAP_SIZE + block) * 4..][..4];
        assert_eq!(light.len(), 1024);
        assert!(at(0, 15)[0] > 240 && at(0, 15)[3] == 255);
        assert!(at(8, 0)[0] > at(8, 0)[2], "torches are warm");
        assert!(at(0, 0)[0] < 20);
        assert_ne!(noise()[..4], noise()[4..8]);
    }
}
