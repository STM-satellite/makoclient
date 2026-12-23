use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use glam::{IVec3, Mat4, Vec3};
use mako_assets::{Animator, BlockAtlas, Image};
use mako_world::SectionPos;
use mako_world::blocks::render_tables;
use wgpu::util::DeviceExt;

use crate::arena::FreeList;
use crate::atlas::{TileMips, data_mip_chain, mip_chain};
use crate::cull::{GpuCull, Record};
use crate::daylight::FogUniform;
use crate::deferred::Deferred;
use crate::frame_uniforms::{FrameUniforms, Slot, slot_binding};
use crate::frustum::Frustum;
use crate::gpu_timing::Readback;
use crate::mesher::{FACE_SLOTS, SectionMesh, TerrainSettings};
use crate::occlusion::Occlusion;
use crate::queue_gate::GatedQueue;
use crate::vertex::PackedVertex;
use crate::visibility::{facing_mask, for_each_run, layout_mask};

pub const MAX_TILES: usize = 4096;
pub const MAX_SECTION_SLOTS: usize = 1 << 18;
const CUTOUT: usize = 1;
const TRANSLUCENT: usize = 2;
const PALETTE_ENTRIES: u32 = 1 << 23;
pub const PAGE_VERTICES: u32 = 1 << 22;
pub const PAGE_VERTICES_INTEGRATED: u32 = 1 << 18;
pub const MAX_QUADS_PER_SECTION: u32 = 4096 * 6;
const VERTEX_SIZE: u64 = std::mem::size_of::<PackedVertex>() as u64;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const SECTION_EXTENT: f32 = 16.0;
const INDIRECT_STRIDE: u64 = std::mem::size_of::<DrawIndexedIndirect>() as u64;
const REGION_CHUNKS: i32 = 8;
const TURN_COS: f32 = 0.996;

const fn id_layout(
    attribute: &'static [wgpu::VertexAttribute; 1],
) -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: 4,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: attribute,
    }
}

const fn id_attribute(location: u32) -> [wgpu::VertexAttribute; 1] {
    [wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Uint32,
        offset: 0,
        shader_location: location,
    }]
}

const SECTION_ID: [wgpu::VertexAttribute; 1] = id_attribute(1);
pub(crate) const SECTION_ID_LAYOUT: wgpu::VertexBufferLayout<'static> = id_layout(&SECTION_ID);

fn instance_ids(device: &wgpu::Device, count: u32) -> wgpu::Buffer {
    let ids: Vec<u32> = (0..count).collect();
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("instance ids"),
        contents: bytemuck::cast_slice(&ids),
        usage: wgpu::BufferUsages::VERTEX,
    })
}

fn page_buffer(device: &wgpu::Device, vertices: u32) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("section vertices"),
        size: u64::from(vertices) * VERTEX_SIZE,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

const CPU_CULL_MAX_CHUNKS_ON_INTEGRATED: u32 = 12;

fn forced_gpu_culling(value: Option<std::ffi::OsString>) -> Option<bool> {
    value.map(|value| value != "0")
}

fn gpu_culling_for(forced: Option<bool>, integrated: bool, render_distance: Option<u32>) -> bool {
    forced.unwrap_or_else(|| {
        !integrated
            || render_distance.is_none_or(|chunks| chunks > CPU_CULL_MAX_CHUNKS_ON_INTEGRATED)
    })
}

pub fn vertex_page_len(device_type: wgpu::DeviceType, max_buffer_size: u64) -> u32 {
    let want = match device_type {
        wgpu::DeviceType::IntegratedGpu | wgpu::DeviceType::Cpu => PAGE_VERTICES_INTEGRATED,
        _ => PAGE_VERTICES,
    };
    let max_verts = (max_buffer_size / VERTEX_SIZE).min(u64::from(u32::MAX)) as u32;
    let min_verts = MAX_QUADS_PER_SECTION * 4;
    if max_verts < min_verts {
        max_verts.max(1)
    } else {
        want.clamp(min_verts, max_verts)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DrawIndexedIndirect {
    index_count: u32,
    instance_count: u32,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
}

struct Region {
    slots: Vec<u32>,
    min_y: i32,
    max_y: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    Outside,
    Partial,
    Inside,
}

fn region_of(pos: SectionPos) -> (i32, i32) {
    (
        pos.x.div_euclid(REGION_CHUNKS),
        pos.z.div_euclid(REGION_CHUNKS),
    )
}

fn region_reach(region: (i32, i32), eye: Vec3, chunks: Option<u32>) -> Reach {
    let Some(chunks) = chunks else {
        return Reach::Inside;
    };
    let chunks = i64::from(chunks);
    let span = |index: i32, eye: f32| {
        let eye = (eye / SECTION_EXTENT).floor() as i64;
        let low = i64::from(index) * i64::from(REGION_CHUNKS);
        let high = low + i64::from(REGION_CHUNKS) - 1;
        let near = if eye < low {
            low - eye
        } else if eye > high {
            eye - high
        } else {
            0
        };
        (near, (low - eye).abs().max((high - eye).abs()))
    };
    let (near_x, far_x) = span(region.0, eye.x);
    let (near_z, far_z) = span(region.1, eye.z);
    if near_x.max(near_z) > chunks {
        Reach::Outside
    } else if far_x.max(far_z) <= chunks {
        Reach::Inside
    } else {
        Reach::Partial
    }
}

struct DrawGroup {
    page: u32,
    offset: u64,
    count: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FrameUniform {
    view_proj: [[f32; 4]; 4],
    light: [f32; 4],
    extra: [f32; 4],
    origin: [i32; 4],
    eye: [f32; 4],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RelativeView {
    pub view_proj: Mat4,
    pub origin: IVec3,
    pub eye: Vec3,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct StaticsUniform {
    tiles: [[f32; 4]; MAX_TILES],
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WorldStats {
    pub sections: u32,
    pub resident_vertices: u64,
    pub pages: u32,
    pub gpu_bytes: u64,
    pub visible_sections: u32,
    pub culled_sections: u32,
    pub occluded_sections: u32,
    pub occlusion_active: bool,
    pub draw_calls: u32,
    pub draw_api_calls: u32,
    pub drawn_quads: u64,
}

struct Page {
    buffer: wgpu::Buffer,
    /// Four bytes per vertex: which block it is from. Only there while a shader pack asks for it.
    entities: Option<wgpu::Buffer>,
    free: FreeList,
}

/// How a shader pack draws one kind of terrain. Its own bind groups have to be set already.
pub(crate) struct PackTerrain<'a> {
    pub pipeline: &'a wgpu::RenderPipeline,
    /// Where the pipeline has the terrain's own bind group.
    pub group: u32,
    /// Whether it reads the block of each vertex, from vertex buffer 2.
    pub entities: bool,
}

/// What `mc_Entity` is per block state: `(id << 4) | meta`, with an id from the pack or the block's own.
pub(crate) type EntityTable = Box<[i32]>;

/// `mc_Entity` where the block is not known.
const NO_ENTITY: i32 = -16;

const ENTITY_SIZE: u64 = std::mem::size_of::<i32>() as u64;

fn entity_buffer(device: &wgpu::Device, vertices: u32) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("section blocks"),
        size: u64::from(vertices) * ENTITY_SIZE,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// The entity stream of a section with `len` vertices.
fn entity_stream(table: &[i32], blocks: &[u16], len: u32, out: &mut Vec<i32>) {
    out.clear();
    for block in blocks {
        let entity = table.get(usize::from(*block)).copied();
        out.extend_from_slice(&[entity.unwrap_or(NO_ENTITY); 4]);
    }
    out.resize(len as usize, NO_ENTITY);
}

#[derive(Clone, Copy)]
struct GpuSection {
    pos: SectionPos,
    min: Vec3,
    bounds: [[i8; 3]; 2],
    page: u32,
    offset: u32,
    len: u32,
    palette: (u32, u32),
    counts: [u32; 3],
    face_counts: [[u32; FACE_SLOTS]; 3],
}

#[derive(Clone, Copy)]
struct Visible {
    dist: f32,
    slot: u32,
    page: u32,
    faces: u8,
    cutout_faces: u8,
}

impl Visible {
    fn mask(&self, kind: usize) -> u8 {
        if kind == CUTOUT {
            self.cutout_faces
        } else {
            self.faces
        }
    }
}

impl GpuSection {
    fn tight_box(&self) -> (Vec3, Vec3) {
        let [lo, hi] = self.bounds.map(|b| self.min + Vec3::from(b.map(f32::from)));
        (lo, hi)
    }

    fn visible(&self, slot: u32, eye: Vec3) -> Visible {
        let max = self.min + Vec3::splat(SECTION_EXTENT);
        let center = self.min + Vec3::splat(SECTION_EXTENT * 0.5);
        let (lo, hi) = self.tight_box();
        Visible {
            dist: (center - eye).length_squared(),
            slot,
            page: self.page,
            faces: facing_mask(eye, lo, hi),
            cutout_faces: facing_mask(eye, self.min, max),
        }
    }
}

fn pack_bounds(bounds: [i8; 3]) -> u32 {
    bounds.iter().enumerate().fold(0, |word, (axis, &b)| {
        word | (u32::from((b as u8).wrapping_add(16)) << (8 * axis))
    })
}

pub struct WorldRenderer {
    device: wgpu::Device,
    queue: GatedQueue,
    pipelines: Deferred<[wgpu::RenderPipeline; 3]>,
    translucent_depth: std::sync::OnceLock<wgpu::RenderPipeline>,
    color_format: wgpu::TextureFormat,
    bind_group: wgpu::BindGroup,
    layout: wgpu::BindGroupLayout,
    frame_buffer: wgpu::Buffer,
    fog_buffer: wgpu::Buffer,
    statics_buffer: wgpu::Buffer,
    origin_buffer: wgpu::Buffer,
    palette_buffer: wgpu::Buffer,
    index_buffer: wgpu::Buffer,
    section_ids: wgpu::Buffer,
    atlas: BlockAtlas,
    tile_override: Option<Vec<[f32; 4]>>,
    terrain: TerrainSettings,
    pages: Vec<Page>,
    spare_page: Option<std::sync::mpsc::Receiver<wgpu::Buffer>>,
    palettes: FreeList,
    slots: Vec<Option<GpuSection>>,
    free_slots: Vec<u32>,
    lookup: HashMap<SectionPos, u32>,
    regions: HashMap<(i32, i32), Region>,
    resident_vertices: u64,
    visible: Vec<Visible>,
    by_page: Vec<Visible>,
    occlusion: Occlusion,
    occlusion_enabled: bool,
    eye_in_solid: bool,
    render_distance: Option<u32>,
    sun_brightness: f32,
    /// The 1.21.11 lightmap's sky light level scales for red/green and blue (0.0: the 1.8.9 formula).
    sky_rg: f32,
    sky_b: f32,
    /// How much of the 1.21.11 boss bar world darkening is applied, 0 to 1 (always 0 for 1.8.9).
    boss_darken: f32,
    gamma: f32,
    ambient_light: f32,
    torch_flicker: f32,
    night_vision: f32,
    fullbright: f32,
    end_light: bool,
    nether_faces: bool,
    atlas_texture: wgpu::Texture,
    atlas_view: wgpu::TextureView,
    /// The `_n` and the `_s` atlas, from when a shader pack first reads them.
    companions: [Option<wgpu::TextureView>; 2],
    checked: [bool; 2],
    animator: Option<Animator>,
    tile_mips: TileMips,
    page_vertices: u32,
    multi_draw: bool,
    indirect_buffer: Option<wgpu::Buffer>,
    page_counts: Vec<u32>,
    indirect: Vec<DrawIndexedIndirect>,
    draw_groups: [Vec<DrawGroup>; 3],
    stats: WorldStats,
    generation: u64,
    prepared: Option<(Mat4, Vec3, u64)>,
    view: Option<(Frustum, Vec3)>,
    ranked_forward: Vec3,
    view_turns: u64,
    cull: Option<GpuCull>,
    gpu_culling: Option<bool>,
    integrated: bool,
    relative: Option<RelativeView>,
    culling_now: bool,
    translucent: Vec<u32>,
    translucent_at: Vec<u32>,
    /// Distinguishes pack changes even when they happen between two queue pumps.
    block_generation: u64,
    entity_table: Option<EntityTable>,
    entity_scratch: Vec<i32>,
    shadow: ShadowDraws,
}

/// The terrain a shader pack's light sees, which is not what the camera sees.
#[derive(Default)]
struct ShadowDraws {
    /// The slots of the sections, by page.
    slots: Vec<(u32, u32)>,
    draws: Vec<DrawIndexedIndirect>,
    /// Which of `draws` are for each kind of terrain and page.
    groups: [Vec<DrawGroup>; 3],
    buffer: Option<wgpu::Buffer>,
}

fn section_origin(pos: SectionPos, tint_base: u32) -> [u32; 4] {
    [
        pos.x.wrapping_mul(16) as u32,
        pos.y.wrapping_mul(16) as u32,
        pos.z.wrapping_mul(16) as u32,
        tint_base,
    ]
}

pub fn within_render_distance(pos: SectionPos, eye: Vec3, chunks: Option<u32>) -> bool {
    let Some(chunks) = chunks else {
        return true;
    };
    let eye_x = (eye.x / SECTION_EXTENT).floor() as i64;
    let eye_z = (eye.z / SECTION_EXTENT).floor() as i64;
    let dx = (i64::from(pos.x) - eye_x).unsigned_abs();
    let dz = (i64::from(pos.z) - eye_z).unsigned_abs();
    dx.max(dz) <= u64::from(chunks)
}

fn tile_table(atlas: &BlockAtlas, fancy: bool) -> [[f32; 4]; MAX_TILES] {
    let tables = render_tables();
    let rect = |name: &str| atlas.tiles.get(name).map(|r| [r.u0, r.v0, r.u1, r.v1]);
    let fallback = rect("stone")
        .or_else(|| {
            atlas
                .tiles
                .values()
                .next()
                .map(|r| [r.u0, r.v0, r.u1, r.v1])
        })
        .unwrap_or([0.0, 0.0, 1.0, 1.0]);
    let mut out = [fallback; MAX_TILES];
    let mut missing = Vec::new();
    let (first_extra, extras) = crate::block_models::installed().map_or((0, &[][..]), |set| {
        (set.first_extra_tile(), set.extra_textures())
    });
    let named = tables
        .texture_names()
        .iter()
        .enumerate()
        .skip(1)
        .chain(extras.iter().enumerate().map(|(i, n)| (first_extra + i, n)));
    for (i, name) in named {
        let chosen = if !fancy && name.starts_with("leaves_") {
            rect(&format!("{name}_opaque")).or_else(|| rect(name))
        } else {
            rect(name)
        };
        match chosen {
            Some(r) if i < MAX_TILES => out[i] = r,
            Some(_) => {}
            None => missing.push(name.as_str()),
        }
    }
    if !missing.is_empty() {
        log::warn!(
            "atlas is missing {} block textures, using fallback: {}",
            missing.len(),
            missing.join(", ")
        );
    }
    out
}

fn write_tile(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    level: u32,
    x: u32,
    y: u32,
    size: u32,
    rgba: &[u8],
) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: level,
            origin: wgpu::Origin3d { x, y, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size * 4),
            rows_per_image: Some(size),
        },
        wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
    );
}

/// A texture with the levels of `chain`. Its values are read as they are, not as sRGB.
fn atlas_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    chain: &[Image],
) -> wgpu::Texture {
    let size = |image: &Image| wgpu::Extent3d {
        width: image.width,
        height: image.height,
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: chain.first().map(size).unwrap_or_default(),
        mip_level_count: chain.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (level, image) in chain.iter().enumerate() {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: level as u32,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &image.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(image.width * 4),
                rows_per_image: Some(image.height),
            },
            size(image),
        );
    }
    texture
}

fn atlas_view_and_sampler(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    image: &Image,
    levels: u8,
) -> (wgpu::Texture, wgpu::TextureView, wgpu::Sampler) {
    let chain = mip_chain(image, levels);
    let mip_level_count = chain.len() as u32;
    let texture = atlas_texture(device, queue, "block atlas", &chain);
    let view = texture.create_view(&Default::default());
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("block atlas"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Nearest,
        min_filter: wgpu::FilterMode::Nearest,
        mipmap_filter: if mip_level_count > 1 {
            wgpu::MipmapFilterMode::Linear
        } else {
            wgpu::MipmapFilterMode::Nearest
        },
        ..Default::default()
    });
    (texture, view, sampler)
}

fn index_data() -> Vec<u32> {
    let mut out = Vec::with_capacity(MAX_QUADS_PER_SECTION as usize * 6);
    for q in 0..MAX_QUADS_PER_SECTION {
        let b = q * 4;
        out.extend_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
    }
    out
}

/// Writes `draws` to `buffer`, which grows as needed.
fn upload_indirect(
    (device, queue): (&wgpu::Device, &GatedQueue),
    label: &str,
    draws: &[DrawIndexedIndirect],
    buffer: &mut Option<wgpu::Buffer>,
) {
    let bytes: &[u8] = bytemuck::cast_slice(draws);
    let size = bytes.len() as u64;
    let fits = buffer.take().filter(|buffer| buffer.size() >= size);
    let buffer = buffer.insert(fits.unwrap_or_else(|| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: size.next_power_of_two().max(1 << 16),
            usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }));
    queue.write_buffer(buffer, 0, bytes);
}

fn world_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    view: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
    frame: wgpu::BindingResource<'_>,
    buffers: [&wgpu::Buffer; 4],
) -> wgpu::BindGroup {
    let [statics, origins, fog, palettes] = buffers;
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("world"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: frame,
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: statics.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(view),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: origins.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: fog.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 6,
                resource: palettes.as_entire_binding(),
            },
        ],
    })
}

fn terrain_pipeline_factory(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    color_format: wgpu::TextureFormat,
) -> impl Fn(
    &str,
    &str,
    Option<wgpu::Face>,
    Option<wgpu::BlendState>,
    bool,
    wgpu::ColorWrites,
) -> wgpu::RenderPipeline {
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("world"),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    let shader = device.create_shader_module(wgpu::include_wgsl!("shader.wgsl"));
    move |label, fragment, cull, blend, depth_write, write_mask| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[
                    Some(wgpu::VertexBufferLayout {
                        array_stride: VERTEX_SIZE,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Uint32x3],
                    }),
                    Some(SECTION_ID_LAYOUT),
                ],
            },
            primitive: wgpu::PrimitiveState {
                cull_mode: cull,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(depth_write),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some(fragment),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend,
                    write_mask,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
    }
}

impl WorldRenderer {
    pub fn new(
        device: &wgpu::Device,
        queue: &GatedQueue,
        uniforms: &FrameUniforms,
        atlas: &BlockAtlas,
        color_format: wgpu::TextureFormat,
        device_type: wgpu::DeviceType,
        multi_draw: bool,
    ) -> Self {
        let page_vertices = vertex_page_len(device_type, device.limits().max_buffer_size);
        if multi_draw {
            log::info!("chunk draws use one GPU command per pass and vertex page");
        } else {
            log::info!("chunk draws use the simple per-section path");
        }
        let cull = (multi_draw && crate::cull::supported(device.features())).then(|| {
            log::info!("chunk sections are culled on the GPU (two-phase depth pyramid)");
            GpuCull::new(device)
        });
        log::info!(
            "chunk vertex pages are {} vertices ({} MiB)",
            page_vertices,
            u64::from(page_vertices) * VERTEX_SIZE / (1024 * 1024)
        );
        let terrain = TerrainSettings::default();
        let (atlas_texture, atlas_view, sampler) =
            atlas_view_and_sampler(device, queue, &atlas.image, terrain.mipmap_levels);

        let fog_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("fog"),
            contents: bytemuck::bytes_of(&FogUniform::disabled()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let statics = StaticsUniform {
            tiles: tile_table(atlas, terrain.fancy),
        };
        let statics_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("statics"),
            contents: bytemuck::bytes_of(&statics),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        });
        let origin_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("section origins"),
            size: (MAX_SECTION_SLOTS * 16) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let palette_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("section tints"),
            size: u64::from(PALETTE_ENTRIES) * 4,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("quad indices"),
            contents: bytemuck::cast_slice(&index_data()),
            usage: wgpu::BufferUsages::INDEX,
        });

        let uniform_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("world"),
            entries: &[
                uniform_entry(0),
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
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 6,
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
        let frame_buffer = uniforms.buffer().clone();
        let bind_group = world_bind_group(
            device,
            &layout,
            &atlas_view,
            &sampler,
            slot_binding(
                &frame_buffer,
                Slot::World,
                std::mem::size_of::<FrameUniform>() as u64,
            ),
            [
                &statics_buffer,
                &origin_buffer,
                &fog_buffer,
                &palette_buffer,
            ],
        );
        let pipelines = {
            let (device, layout) = (device.clone(), layout.clone());
            Deferred::after_first_frame(move || {
                let make = terrain_pipeline_factory(&device, &layout, color_format);
                let back = Some(wgpu::Face::Back);
                let all = wgpu::ColorWrites::ALL;
                [
                    make("opaque", "fs_opaque", back, None, true, all),
                    make("cutout", "fs_cutout", None, None, true, all),
                    make(
                        "translucent",
                        "fs_translucent",
                        back,
                        Some(wgpu::BlendState::ALPHA_BLENDING),
                        false,
                        all,
                    ),
                ]
            })
        };

        Self {
            device: device.clone(),
            queue: queue.clone(),
            pipelines,
            translucent_depth: Default::default(),
            color_format,
            bind_group,
            layout,
            frame_buffer,
            fog_buffer,
            statics_buffer,
            origin_buffer,
            palette_buffer,
            index_buffer,
            section_ids: instance_ids(device, MAX_SECTION_SLOTS as u32),
            atlas: atlas.clone(),
            tile_override: None,
            terrain,
            pages: Vec::new(),
            spare_page: None,
            palettes: FreeList::new(PALETTE_ENTRIES),
            slots: Vec::new(),
            free_slots: Vec::new(),
            lookup: HashMap::new(),
            regions: HashMap::new(),
            resident_vertices: 0,
            visible: Vec::new(),
            by_page: Vec::new(),
            occlusion: Occlusion::default(),
            occlusion_enabled: true,
            eye_in_solid: false,
            render_distance: None,
            sun_brightness: 1.0,
            sky_rg: 0.0,
            sky_b: 0.0,
            boss_darken: 0.0,
            gamma: 0.0,
            ambient_light: 0.0,
            torch_flicker: 0.0,
            night_vision: 0.0,
            fullbright: 0.0,
            end_light: false,
            nether_faces: false,
            atlas_texture,
            atlas_view,
            companions: [None, None],
            checked: [false; 2],
            animator: None,
            tile_mips: TileMips::default(),
            page_vertices,
            multi_draw,
            indirect_buffer: None,
            page_counts: Vec::new(),
            indirect: Vec::new(),
            draw_groups: [Vec::new(), Vec::new(), Vec::new()],
            stats: WorldStats::default(),
            generation: 0,
            prepared: None,
            view: None,
            ranked_forward: Vec3::ZERO,
            view_turns: 0,
            cull,
            gpu_culling: forced_gpu_culling(std::env::var_os("MAKO_GPU_CULL")),
            integrated: device_type == wgpu::DeviceType::IntegratedGpu,
            relative: None,
            culling_now: false,
            translucent: Vec::new(),
            translucent_at: Vec::new(),
            block_generation: 0,
            entity_table: None,
            entity_scratch: Vec::new(),
            shadow: ShadowDraws::default(),
        }
    }

    pub(crate) fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    /// Whether synchronous section rebuilds need per-quad states too.
    pub fn needs_block_ids(&self) -> bool {
        self.entity_table.is_some()
    }

    pub(crate) fn block_generation(&self) -> Option<u64> {
        self.needs_block_ids().then_some(self.block_generation)
    }

    /// Release the terrain streams, shadow draws and depth pipeline on unload.
    pub(crate) fn clear_pack_resources(&mut self) {
        self.set_entity_table(None);
        self.shadow = ShadowDraws::default();
        self.companions = [None, None];
        self.checked = [false; 2];
        self.translucent_depth.take();
    }

    /// Starts (or stops) keeping the block of each vertex on the GPU.
    pub(crate) fn set_entity_table(&mut self, table: Option<EntityTable>) {
        if table.is_none() && self.entity_table.is_none() {
            return;
        }
        self.entity_table = table;
        let Some(table) = &self.entity_table else {
            self.entity_scratch = Vec::new();
            for page in &mut self.pages {
                page.entities = None;
            }
            return;
        };
        self.block_generation = self.block_generation.wrapping_add(1);
        for page in &mut self.pages {
            page.entities
                .get_or_insert_with(|| entity_buffer(&self.device, self.page_vertices));
        }
        // Existing sections have no CPU copy of their states. Use the unknown
        // sentinel until the queue replaces them, not stale IDs from another pack.
        for section in self.slots.iter().flatten() {
            entity_stream(table, &[], section.len, &mut self.entity_scratch);
            if let Some(buffer) = &self.pages[section.page as usize].entities {
                self.queue.write_buffer(
                    buffer,
                    u64::from(section.offset) * ENTITY_SIZE,
                    bytemuck::cast_slice(&self.entity_scratch),
                );
            }
        }
    }

    fn upload_blocks(&mut self, mesh: &SectionMesh, page: usize, offset: u32) {
        if let (Some(table), Some(buffer)) = (&self.entity_table, &self.pages[page].entities) {
            let len = mesh.vertices.len() as u32;
            entity_stream(table, &mesh.blocks, len, &mut self.entity_scratch);
            self.queue.write_buffer(
                buffer,
                u64::from(offset) * ENTITY_SIZE,
                bytemuck::cast_slice(&self.entity_scratch),
            );
        }
    }

    /// Draws one kind of terrain (0 opaque, 1 cutout, 2 translucent), with a shader pack's pipeline if there is
    /// one. `late` is the second half of two-phase culling.
    pub(crate) fn draw_kind(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        kind: usize,
        late: bool,
        look: Option<&PackTerrain<'_>>,
    ) {
        let kinds = kind..kind + 1;
        if self.culling_now && kind != TRANSLUCENT {
            self.draw_culled_with(pass, kinds, u32::from(late), look);
        } else if !late {
            let batched = self.multi_draw && kind != TRANSLUCENT;
            self.draw_kinds_with(pass, kinds, batched, look);
        }
    }

    /// The translucent terrain draws no depth, so that what is behind it can still be drawn. Shader packs need
    /// to know where the water is, though: this draws nothing but that, after the color.
    pub(crate) fn draw_translucent_depth(&self, pass: &mut wgpu::RenderPass<'_>) {
        let look = PackTerrain {
            pipeline: self.translucent_depth.get_or_init(|| {
                let make = terrain_pipeline_factory(&self.device, &self.layout, self.color_format);
                make(
                    "translucent depth",
                    "fs_cutout",
                    Some(wgpu::Face::Back),
                    None,
                    true,
                    wgpu::ColorWrites::empty(),
                )
            }),
            group: 0,
            entities: false,
        };
        self.draw_kind(pass, TRANSLUCENT, false, Some(&look));
    }

    /// Finds the sections for `draw_shadow`. `view_proj` maps positions relative to the render origin, and nothing
    /// further than `reach` from the eye casts a shadow. Call after `prepare`.
    pub(crate) fn prepare_shadow(&mut self, view_proj: &Mat4, reach: Option<f32>) {
        profiling::scope!("world prepare shadow");
        let Some(relative) = self.relative else {
            return;
        };
        let frustum = Frustum::from_view_proj(view_proj);
        let shift = relative.origin.as_vec3();
        let shadow = &mut self.shadow;
        shadow.slots.clear();
        shadow.draws.clear();
        shadow.groups.iter_mut().for_each(Vec::clear);
        for (slot, section) in (0..).zip(&self.slots) {
            let Some(section) = section else { continue };
            let (lo, hi) = section.tight_box();
            let (lo, hi) = (lo - shift, hi - shift);
            let near = relative.eye.clamp(lo, hi);
            if reach.is_none_or(|reach| near.distance_squared(relative.eye) <= reach * reach)
                && frustum.intersects_aabb(lo, hi)
            {
                shadow.slots.push((section.page, slot));
            }
        }
        shadow.slots.sort_unstable();
        for (kind, groups) in shadow.groups.iter_mut().enumerate() {
            for (page, slot) in &shadow.slots {
                let Some(section) = &self.slots[*slot as usize] else {
                    continue;
                };
                if section.counts[kind] == 0 {
                    continue;
                }
                if groups.last().is_none_or(|group| group.page != *page) {
                    groups.push(DrawGroup {
                        page: *page,
                        offset: shadow.draws.len() as u64 * INDIRECT_STRIDE,
                        count: 0,
                    });
                }
                if let Some(group) = groups.last_mut() {
                    group.count += 1;
                }
                let before: u32 = section.counts[..kind].iter().sum();
                shadow.draws.push(DrawIndexedIndirect {
                    index_count: section.counts[kind] / 4 * 6,
                    instance_count: 1,
                    first_index: 0,
                    base_vertex: (section.offset + before) as i32,
                    first_instance: *slot,
                });
            }
        }
        if self.multi_draw && !shadow.draws.is_empty() {
            upload_indirect(
                (&self.device, &self.queue),
                "shadow draws",
                &shadow.draws,
                &mut shadow.buffer,
            );
        }
    }

    /// Draws one kind of the terrain that `prepare_shadow` found.
    pub(crate) fn draw_shadow(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        kind: usize,
        look: &PackTerrain<'_>,
    ) {
        let shadow = &self.shadow;
        let groups = &shadow.groups[kind];
        if groups.is_empty() {
            return;
        }
        pass.set_bind_group(look.group, &self.bind_group, &[]);
        pass.set_index_buffer(self.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
        pass.set_vertex_buffer(1, self.section_ids.slice(..));
        pass.set_pipeline(look.pipeline);
        for group in groups {
            self.set_page(pass, group.page, Some(look));
            match shadow.buffer.as_ref().filter(|_| self.multi_draw) {
                Some(buffer) => {
                    pass.multi_draw_indexed_indirect(buffer, group.offset, group.count);
                }
                None => {
                    let first = (group.offset / INDIRECT_STRIDE) as usize;
                    for draw in &shadow.draws[first..first + group.count as usize] {
                        pass.draw_indexed(
                            0..draw.index_count,
                            draw.base_vertex,
                            draw.first_instance..draw.first_instance + 1,
                        );
                    }
                }
            }
        }
    }

    fn set_look(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        kind: usize,
        look: Option<&PackTerrain<'_>>,
    ) {
        pass.set_pipeline(look.map_or_else(|| &self.pipelines[kind], |look| look.pipeline));
    }

    fn set_page(&self, pass: &mut wgpu::RenderPass<'_>, page: u32, look: Option<&PackTerrain<'_>>) {
        let page = &self.pages[page as usize];
        pass.set_vertex_buffer(0, page.buffer.slice(..));
        if look.is_some_and(|look| look.entities)
            && let Some(entities) = &page.entities
        {
            pass.set_vertex_buffer(2, entities.slice(..));
        }
    }

    pub fn atlas_view(&self) -> &wgpu::TextureView {
        &self.atlas_view
    }

    /// The `_n` and the `_s` textures of the atlas, each only if it is `wanted` and there are any.
    pub(crate) fn companions(&mut self, wanted: [bool; 2]) -> [Option<wgpu::TextureView>; 2] {
        let Self {
            atlas,
            companions,
            device,
            queue,
            terrain,
            ..
        } = self;
        let images = [
            ("block normals", "_n", crate::atlas::FLAT_NORMAL),
            ("block specular", "_s", crate::atlas::NO_SPECULAR),
        ];
        for (index, ((slot, wanted), (label, suffix, default))) in
            companions.iter_mut().zip(wanted).zip(images).enumerate()
        {
            if !wanted {
                *slot = None;
                self.checked[index] = false;
                continue;
            }
            if std::mem::replace(&mut self.checked[index], true) {
                continue;
            }
            if let Some(image) = crate::atlas::companion(atlas, suffix, default) {
                let chain = data_mip_chain(&image, terrain.mipmap_levels);
                let texture = atlas_texture(device, queue, label, &chain);
                *slot = Some(texture.create_view(&Default::default()));
            }
        }
        companions.clone()
    }

    pub fn light_params(&self) -> [f32; 4] {
        [
            self.sun_brightness,
            self.gamma,
            self.ambient_light,
            self.torch_flicker,
        ]
    }

    pub fn light_extra(&self) -> [f32; 4] {
        [
            if self.nether_faces {
                -1.0
            } else {
                f32::from(u8::from(self.end_light))
            },
            self.brightening(),
            self.torch_flicker,
            self.sky_rg,
        ]
    }

    pub fn set_animations(&mut self, animator: Animator) {
        self.animator = (!animator.is_empty()).then_some(animator);
    }

    pub fn advance_animations(&mut self, seconds: f64, all: bool) {
        profiling::scope!("animated textures");
        let Some(animator) = &mut self.animator else {
            return;
        };
        let texture = &self.atlas_texture;
        let queue = &self.queue;
        let levels = texture.mip_level_count();
        let mips = &mut self.tile_mips;
        animator.advance(seconds, all, |update| {
            write_tile(
                queue,
                texture,
                0,
                update.x,
                update.y,
                update.size,
                update.rgba,
            );
            mips.for_each_level(update.rgba, update.size, levels, |level, size, rgba| {
                write_tile(
                    queue,
                    texture,
                    level,
                    update.x >> level,
                    update.y >> level,
                    size,
                    rgba,
                );
            });
        });
    }

    pub fn stats(&self) -> WorldStats {
        self.stats
    }

    pub fn update_section(&mut self, pos: SectionPos, mesh: SectionMesh) {
        self.upload_section(pos, &mesh);
    }

    pub fn upload_section(&mut self, pos: SectionPos, mesh: &SectionMesh) {
        profiling::scope!("update_section");
        self.generation += 1;
        self.occlusion.record(pos, mesh.connectivity);
        if mesh.is_empty() || mesh.quad_count() > MAX_QUADS_PER_SECTION as usize {
            self.drop_resident(pos);
            return;
        }
        let len = mesh.vertices.len() as u32;
        let slot = match self.lookup.get(&pos).copied() {
            Some(slot) => {
                self.release_allocation(slot);
                slot
            }
            None => {
                let slot = match self.free_slots.pop() {
                    Some(slot) => slot,
                    None if self.slots.len() < MAX_SECTION_SLOTS => {
                        self.slots.push(None);
                        (self.slots.len() - 1) as u32
                    }
                    None => {
                        log::warn!("out of section slots, dropping {pos:?}");
                        return;
                    }
                };
                self.lookup.insert(pos, slot);
                let region = self.regions.entry(region_of(pos)).or_insert(Region {
                    slots: Vec::new(),
                    min_y: pos.y,
                    max_y: pos.y,
                });
                region.slots.push(slot);
                region.min_y = region.min_y.min(pos.y);
                region.max_y = region.max_y.max(pos.y);
                slot
            }
        };
        let tints = mesh.used_tints();
        let tint_len = tints.len() as u32;
        let Some(tint_base) = self.palettes.alloc(tint_len) else {
            log::warn!("out of tint palette space, dropping {pos:?}");
            self.drop_resident(pos);
            return;
        };
        let Some((page, offset)) = self.allocate(len) else {
            log::warn!("cannot allocate {len} vertices for {pos:?}");
            self.palettes.free(tint_base, tint_len);
            self.drop_resident(pos);
            return;
        };
        self.queue.write_buffer(
            &self.pages[page].buffer,
            u64::from(offset) * VERTEX_SIZE,
            bytemuck::cast_slice(&mesh.vertices),
        );
        let min = Vec3::new(
            (pos.x * 16) as f32,
            (pos.y * 16) as f32,
            (pos.z * 16) as f32,
        );
        self.queue.write_buffer(
            &self.origin_buffer,
            u64::from(slot) * 16,
            bytemuck::bytes_of(&section_origin(pos, tint_base)),
        );
        self.queue.write_buffer(
            &self.palette_buffer,
            u64::from(tint_base) * 4,
            bytemuck::cast_slice(tints),
        );
        self.upload_blocks(mesh, page, offset);
        self.resident_vertices += u64::from(len);
        self.slots[slot as usize] = Some(GpuSection {
            pos,
            min,
            bounds: mesh.bounds,
            page: page as u32,
            offset,
            len,
            palette: (tint_base, tint_len),
            counts: mesh.counts,
            face_counts: mesh.face_counts,
        });
        self.track_section(slot);
    }

    pub(crate) fn set_atlas(&mut self, atlas: &BlockAtlas) {
        self.atlas = atlas.clone();
        self.rebuild_atlas();
        self.update_tiles();
    }

    pub fn set_eye_in_solid(&mut self, solid: bool) {
        if self.eye_in_solid != solid {
            self.eye_in_solid = solid;
            self.generation += 1;
        }
    }

    pub fn set_occlusion_culling(&mut self, enabled: bool) {
        if self.occlusion_enabled != enabled {
            self.occlusion_enabled = enabled;
            self.generation += 1;
        }
    }

    pub fn set_occlusion_refresh(&mut self, refresh: std::time::Duration) {
        self.occlusion.set_refresh(refresh);
    }

    pub fn set_fog(&self, fog: &FogUniform) {
        self.queue
            .write_buffer(&self.fog_buffer, 0, bytemuck::bytes_of(fog));
    }

    pub fn set_relative_view(&mut self, relative: Option<RelativeView>) {
        self.relative = relative;
    }

    pub fn set_render_distance(&mut self, chunks: Option<u32>) {
        if self.render_distance != chunks {
            self.render_distance = chunks;
            self.occlusion.set_view_chunks(chunks);
            self.generation += 1;
        }
    }

    pub fn set_sun_brightness(&mut self, brightness: f32) {
        self.sun_brightness = brightness.clamp(0.0, 1.0);
    }

    /// The 1.21.11 boss bar world darkening, 0 to 1; terrain light is multiplied by the measured
    /// factor for it (the wither's `darken` flag).
    pub fn set_boss_darken(&mut self, amount: f32) {
        self.boss_darken = amount.clamp(0.0, 1.0);
    }

    pub fn set_sky_scale(&mut self, red_green: f32, blue: f32) {
        self.sky_rg = red_green.clamp(0.0, 1.0);
        self.sky_b = blue.clamp(0.0, 1.0);
    }

    pub fn lighting(&self) -> crate::daylight::Lighting {
        crate::daylight::Lighting {
            sun: self.sun_brightness,
            gamma: self.gamma,
            ambient: self.ambient_light,
            flicker: self.torch_flicker,
            end: self.end_light,
            night_vision: self.brightening(),
            sky_rg: self.sky_rg,
            sky_b: self.sky_b,
        }
    }

    fn brightening(&self) -> f32 {
        self.night_vision.max(self.fullbright)
    }

    pub fn set_night_vision(&mut self, strength: f32) {
        self.night_vision = strength.clamp(0.0, 1.0);
    }

    pub fn set_fullbright(&mut self, strength: f32) {
        self.fullbright = if strength.is_finite() {
            strength.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }

    pub fn set_torch_flicker(&mut self, flicker: f32) {
        self.torch_flicker = flicker;
    }

    pub fn set_nether_faces(&mut self, nether: bool) {
        self.nether_faces = nether;
    }

    pub fn set_end_light(&mut self, end: bool) {
        self.end_light = end;
    }

    pub fn set_gamma(&mut self, gamma: f32) {
        self.gamma = gamma.clamp(0.0, 1.0);
    }

    pub fn set_ambient_light(&mut self, ambient: f32) {
        self.ambient_light = ambient.clamp(0.0, 1.0);
    }

    pub fn terrain_settings(&self) -> TerrainSettings {
        self.terrain
    }

    pub fn set_terrain_settings(&mut self, settings: TerrainSettings) {
        let settings = TerrainSettings {
            smooth_lighting: settings.smooth_lighting.min(2),
            mipmap_levels: settings.mipmap_levels.min(4),
            ..settings
        };
        if settings == self.terrain {
            return;
        }
        let old = self.terrain;
        self.terrain = settings;
        if settings.mipmap_levels != old.mipmap_levels {
            self.rebuild_atlas();
        }
        if settings.fancy != old.fancy {
            self.update_tiles();
        }
    }

    fn rebuild_atlas(&mut self) {
        let (texture, view, sampler) = atlas_view_and_sampler(
            &self.device,
            &self.queue,
            &self.atlas.image,
            self.terrain.mipmap_levels,
        );
        self.bind_group = world_bind_group(
            &self.device,
            &self.layout,
            &view,
            &sampler,
            slot_binding(
                &self.frame_buffer,
                Slot::World,
                std::mem::size_of::<FrameUniform>() as u64,
            ),
            [
                &self.statics_buffer,
                &self.origin_buffer,
                &self.fog_buffer,
                &self.palette_buffer,
            ],
        );
        self.atlas_texture = texture;
        self.atlas_view = view;
        self.companions = [None, None];
        self.checked = [false; 2];
    }

    pub fn set_tile_table(&mut self, tiles: Vec<[f32; 4]>) {
        self.tile_override = Some(tiles);
        self.update_tiles();
    }

    /// Back to the tiles of the block atlas, as before any `set_tile_table`.
    pub fn clear_tile_table(&mut self) {
        self.tile_override = None;
        self.update_tiles();
    }

    /// Drops the override without rebuilding the tiles, for a caller that
    /// sets a new block atlas right after (that rebuilds them once).
    pub fn forget_tile_table(&mut self) {
        self.tile_override = None;
    }

    fn update_tiles(&mut self) {
        let tiles = match &self.tile_override {
            Some(table) => {
                let mut out = [table.first().copied().unwrap_or([0.0, 0.0, 1.0, 1.0]); MAX_TILES];
                for (slot, rect) in out.iter_mut().zip(table) {
                    *slot = *rect;
                }
                out
            }
            None => tile_table(&self.atlas, self.terrain.fancy),
        };
        let statics = StaticsUniform { tiles };
        self.queue
            .write_buffer(&self.statics_buffer, 0, bytemuck::bytes_of(&statics));
    }

    pub fn render_distance(&self) -> Option<u32> {
        self.render_distance
    }

    pub fn occlusion_culling(&self) -> bool {
        self.occlusion_enabled
    }

    pub fn clear(&mut self) {
        self.generation += 1;
        self.occlusion.clear();
        let resident: Vec<SectionPos> = self.resident_positions().collect();
        for pos in resident {
            self.remove_section(pos);
        }
    }

    pub fn remove_section(&mut self, pos: SectionPos) {
        self.generation += 1;
        self.occlusion.forget(pos);
        self.drop_resident(pos);
    }

    fn record(s: &GpuSection) -> Record {
        let faces: [u32; 3 * FACE_SLOTS] = bytemuck::cast(s.face_counts);
        Record {
            min: s.min.to_array(),
            page: s.page,
            offset: s.offset,
            counts: s.counts,
            faces,
            bounds: s.bounds.map(pack_bounds),
            pad: 0,
        }
    }

    fn track_section(&mut self, slot: u32) {
        let Some(s) = self.slots[slot as usize] else {
            return;
        };
        if s.counts[2] > 0 {
            if self.translucent_at.len() <= slot as usize {
                self.translucent_at.resize(slot as usize + 1, u32::MAX);
            }
            self.translucent_at[slot as usize] = self.translucent.len() as u32;
            self.translucent.push(slot);
        }
        let Some(cull) = &mut self.cull else {
            return;
        };
        cull.add_section(&self.queue, slot, s.page, s.counts, s.min);
        if cull.needs_slots(self.slots.len() as u32) {
            cull.grow_slots(self.slots.len() as u32);
            let records: Vec<Record> = self
                .slots
                .iter()
                .map(|s| s.as_ref().map_or_else(Record::default, Self::record))
                .collect();
            self.queue
                .write_buffer(cull.records(), 0, bytemuck::cast_slice(&records));
        } else {
            cull.write_record(&self.queue, slot, &Self::record(&s));
        }
    }

    fn untrack_translucent(&mut self, slot: u32) {
        let Some(&at) = self.translucent_at.get(slot as usize) else {
            return;
        };
        if at == u32::MAX {
            return;
        }
        self.translucent_at[slot as usize] = u32::MAX;
        self.translucent.swap_remove(at as usize);
        if let Some(&moved) = self.translucent.get(at as usize) {
            self.translucent_at[moved as usize] = at;
        }
    }

    pub fn set_depth(&mut self, depth: &wgpu::TextureView, width: u32, height: u32) {
        if let Some(cull) = &mut self.cull {
            cull.set_depth(depth, width, height);
        }
    }

    pub fn reset_gpu_culling(&mut self) {
        self.force_gpu_culling(forced_gpu_culling(std::env::var_os("MAKO_GPU_CULL")));
    }

    pub fn set_gpu_culling(&mut self, enabled: bool) {
        self.force_gpu_culling(Some(enabled));
    }

    fn force_gpu_culling(&mut self, forced: Option<bool>) {
        if self.gpu_culling != forced {
            self.gpu_culling = forced;
            self.prepared = None;
        }
    }

    pub fn culls_on_gpu(&self) -> bool {
        self.culling_now
    }

    pub fn culls_this_frame(&self) -> bool {
        self.culling_now && self.cull.as_ref().is_some_and(GpuCull::runs)
    }

    pub fn cull_splits(&self) -> bool {
        self.cull.as_ref().is_some_and(GpuCull::splits)
    }

    pub fn cull_early(&mut self, encoder: &mut wgpu::CommandEncoder) -> Option<Readback> {
        match (self.culling_now, &mut self.cull) {
            (true, Some(cull)) => cull.cull_early(encoder),
            _ => None,
        }
    }

    pub fn cull_late(&mut self, encoder: &mut wgpu::CommandEncoder) -> Option<Readback> {
        match (self.culling_now, &mut self.cull) {
            (true, Some(cull)) => cull.cull_late(encoder),
            _ => None,
        }
    }

    pub fn draw_late(&self, pass: &mut wgpu::RenderPass<'_>) {
        profiling::scope!("world draw late");
        self.draw_culled(pass, 0..2, 1);
    }

    fn draw_culled(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        kinds: std::ops::Range<usize>,
        phase: u32,
    ) {
        self.draw_culled_with(pass, kinds, phase, None);
    }

    fn draw_culled_with(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        kinds: std::ops::Range<usize>,
        phase: u32,
        look: Option<&PackTerrain<'_>>,
    ) {
        let Some(cull) = &self.cull else {
            return;
        };
        pass.set_bind_group(look.map_or(0, |look| look.group), &self.bind_group, &[]);
        pass.set_index_buffer(self.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
        pass.set_vertex_buffer(1, self.section_ids.slice(..));
        for kind in kinds {
            self.set_look(pass, kind, look);
            for (page, command, count, room) in cull.draws(kind, phase) {
                self.set_page(pass, page, look);
                pass.multi_draw_indexed_indirect_count(
                    &cull.commands,
                    command,
                    &cull.counts,
                    count,
                    room,
                );
            }
        }
    }

    fn drop_resident(&mut self, pos: SectionPos) {
        let Some(slot) = self.lookup.remove(&pos) else {
            return;
        };
        self.release_allocation(slot);
        self.slots[slot as usize] = None;
        self.free_slots.push(slot);
        if let Some(cull) = &self.cull {
            cull.write_record(&self.queue, slot, &Record::default());
        }
        let key = region_of(pos);
        if let Some(region) = self.regions.get_mut(&key) {
            region.slots.retain(|s| *s != slot);
            if region.slots.is_empty() {
                self.regions.remove(&key);
            }
        }
    }

    fn release_allocation(&mut self, slot: u32) {
        if let Some(s) = self.slots[slot as usize].take() {
            self.pages[s.page as usize].free.free(s.offset, s.len);
            self.palettes.free(s.palette.0, s.palette.1);
            self.resident_vertices -= u64::from(s.len);
            if let Some(cull) = &mut self.cull {
                cull.remove_section(&self.queue, slot, s.page, s.counts);
            }
            if s.counts[2] > 0 {
                self.untrack_translucent(slot);
            }
        }
    }

    fn allocate(&mut self, len: u32) -> Option<(usize, u32)> {
        let found = self
            .pages
            .iter_mut()
            .enumerate()
            .find_map(|(i, page)| page.free.alloc(len).map(|offset| (i, offset)));
        let found = match found {
            Some(found) => Some(found),
            None if len <= self.page_vertices => {
                let buffer = self.take_page_buffer();
                let mut free = FreeList::new(self.page_vertices);
                let offset = free.alloc(len)?;
                let entities = self.entity_table.is_some();
                self.pages.push(Page {
                    buffer,
                    entities: entities.then(|| entity_buffer(&self.device, self.page_vertices)),
                    free,
                });
                Some((self.pages.len() - 1, offset))
            }
            None => None,
        };
        self.keep_spare_page(len);
        found
    }

    fn keep_spare_page(&mut self, len: u32) {
        let capacity = self.pages.len() as u64 * u64::from(self.page_vertices);
        let headroom = capacity.saturating_sub(self.resident_vertices + u64::from(len));
        if self.spare_page.is_some() || headroom >= u64::from(self.page_vertices / 2) {
            return;
        }
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        let device = self.device.clone();
        let vertices = self.page_vertices;
        let spawned = std::thread::Builder::new()
            .name("vertex page".into())
            .spawn(move || {
                let _ = send.send(page_buffer(&device, vertices));
            });
        if spawned.is_ok() {
            self.spare_page = Some(receive);
        }
    }

    fn take_page_buffer(&mut self) -> wgpu::Buffer {
        self.spare_page
            .take()
            .and_then(|spare| spare.recv().ok())
            .unwrap_or_else(|| page_buffer(&self.device, self.page_vertices))
    }

    pub fn prepare(&mut self, uniforms: &mut FrameUniforms, view_proj: &Mat4, eye: Vec3) {
        profiling::scope!("world prepare");
        let relative = self.relative.unwrap_or(RelativeView {
            view_proj: *view_proj,
            origin: IVec3::ZERO,
            eye,
        });
        let uniform = FrameUniform {
            view_proj: relative.view_proj.to_cols_array_2d(),
            light: [
                self.sun_brightness,
                self.gamma,
                self.ambient_light,
                self.torch_flicker,
            ],
            extra: self.light_extra(),
            // The fourth lane carries the boss darkening as float bits; the terrain shader reads it.
            origin: relative
                .origin
                .extend(self.boss_darken.to_bits() as i32)
                .to_array(),
            eye: relative.eye.extend(self.sky_b).to_array(),
        };
        uniforms.set(Slot::World, bytemuck::bytes_of(&uniform));
        let frustum = Frustum::from_view_proj(&relative.view_proj);
        let shift = relative.origin.as_vec3();
        self.culling_now = !self.lookup.is_empty()
            && gpu_culling_for(self.gpu_culling, self.integrated, self.render_distance)
            && self.cull.as_ref().is_some_and(GpuCull::has_depth);
        if let (false, Some(cull)) = (self.culling_now, &mut self.cull) {
            cull.forget();
        }
        if let (true, Some(cull)) = (self.culling_now, &mut self.cull) {
            cull.prepare(
                &self.queue,
                uniforms,
                &relative.view_proj,
                frustum.planes(),
                eye,
                relative.origin,
                relative.eye,
                self.render_distance,
                self.slots.len() as u32,
                self.pages.len() as u32,
                self.occlusion_enabled,
            );
        }
        let key = (*view_proj, eye, self.generation);
        if self.prepared == Some(key) {
            if self.culling_now {
                self.gpu_stats();
            }
            return;
        }
        self.prepared = Some(key);
        self.view = Some((frustum, shift));
        if frustum.forward().dot(self.ranked_forward) < TURN_COS {
            self.ranked_forward = frustum.forward();
            self.view_turns += 1;
        }
        self.visible.clear();
        let reached = if self.occlusion_enabled
            && !self.eye_in_solid
            && (!self.culling_now || !self.translucent.is_empty())
        {
            self.occlusion.flood(eye)
        } else {
            None
        };
        let occlusion_active = reached.is_some();
        let resident = self.resident_vertices;
        let sections = self.lookup.len() as u32;
        let mut occluded = 0u32;
        if self.culling_now {
            for &slot in &self.translucent {
                let Some(s) = &self.slots[slot as usize] else {
                    continue;
                };
                let (lo, hi) = s.tight_box();
                if !within_render_distance(s.pos, eye, self.render_distance)
                    || !frustum.intersects_aabb(lo - shift, hi - shift)
                    || reached.is_some_and(|r| !r.contains(s.pos))
                {
                    continue;
                }
                self.visible.push(s.visible(slot, eye));
            }
            if occlusion_active && self.occlusion.is_stale() {
                self.prepared = None;
            }
            self.visible.sort_unstable_by_key(|v| v.dist.to_bits());
            self.gpu_stats();
            return;
        }
        for (&key, region) in &self.regions {
            let reach = region_reach(key, eye, self.render_distance);
            if reach == Reach::Outside {
                continue;
            }
            let extent = SECTION_EXTENT * REGION_CHUNKS as f32;
            let min = Vec3::new(
                key.0 as f32 * extent,
                region.min_y as f32 * SECTION_EXTENT,
                key.1 as f32 * extent,
            );
            let max = Vec3::new(
                min.x + extent,
                (region.max_y + 1) as f32 * SECTION_EXTENT,
                min.z + extent,
            );
            if !frustum.intersects_aabb(min - shift, max - shift) {
                continue;
            }
            for &slot in &region.slots {
                let Some(s) = &self.slots[slot as usize] else {
                    continue;
                };
                if reach == Reach::Partial
                    && !within_render_distance(s.pos, eye, self.render_distance)
                {
                    continue;
                }
                let (lo, hi) = s.tight_box();
                if !frustum.intersects_aabb(lo - shift, hi - shift) {
                    continue;
                }
                if reached.is_some_and(|r| !r.contains(s.pos)) {
                    occluded += 1;
                    continue;
                }
                self.visible.push(s.visible(slot, eye));
            }
        }
        if occlusion_active && self.occlusion.is_stale() {
            self.prepared = None;
        }
        self.visible.sort_unstable_by_key(|v| v.dist.to_bits());
        self.sort_by_page();

        let (draw_calls, draw_api_calls, quads) = if self.multi_draw {
            let groups = self.build_indirect();
            let (translucent_draws, translucent_quads) = self.translucent_draws();
            (
                self.indirect.len() as u32 + translucent_draws,
                groups + translucent_draws,
                self.indirect_quads() + translucent_quads,
            )
        } else {
            let (draws, quads) = self.count_direct_draws();
            (draws, draws, quads)
        };
        self.stats = WorldStats {
            sections,
            resident_vertices: resident,
            pages: self.pages.len() as u32,
            gpu_bytes: self.pages.len() as u64 * u64::from(self.page_vertices) * VERTEX_SIZE,
            visible_sections: self.visible.len() as u32,
            culled_sections: sections - self.visible.len() as u32 - occluded,
            occluded_sections: occluded,
            occlusion_active,
            draw_calls,
            draw_api_calls,
            drawn_quads: quads,
        };
    }

    fn gpu_stats(&mut self) {
        let Some(cull) = &self.cull else {
            return;
        };
        let gpu = cull.stats();
        let sections = self.lookup.len() as u32;
        let (translucent_draws, translucent_quads) = self.translucent_draws();
        let culled_api_calls: usize = (0..2)
            .flat_map(|kind| (0..2).map(move |phase| (kind, phase)))
            .map(|(kind, phase)| cull.draws(kind, phase).count())
            .sum();
        self.stats = WorldStats {
            sections,
            resident_vertices: self.resident_vertices,
            pages: self.pages.len() as u32,
            gpu_bytes: self.pages.len() as u64 * u64::from(self.page_vertices) * VERTEX_SIZE,
            visible_sections: gpu.visible,
            culled_sections: sections.saturating_sub(gpu.visible + gpu.occluded),
            occluded_sections: gpu.occluded,
            occlusion_active: cull.splits(),
            draw_calls: gpu.draws + translucent_draws,
            draw_api_calls: culled_api_calls as u32 + translucent_draws,
            drawn_quads: u64::from(gpu.quads) + translucent_quads,
        };
    }

    fn sort_by_page(&mut self) {
        self.page_counts.clear();
        self.page_counts.resize(self.pages.len() + 1, 0);
        for v in &self.visible {
            self.page_counts[v.page as usize + 1] += 1;
        }
        for i in 1..self.page_counts.len() {
            self.page_counts[i] += self.page_counts[i - 1];
        }
        self.by_page.clear();
        self.by_page.resize(
            self.visible.len(),
            Visible {
                dist: 0.0,
                slot: 0,
                page: 0,
                faces: 0,
                cutout_faces: 0,
            },
        );
        for v in &self.visible {
            let at = &mut self.page_counts[v.page as usize];
            self.by_page[*at as usize] = *v;
            *at += 1;
        }
    }

    fn write_indirect(&mut self) {
        upload_indirect(
            (&self.device, &self.queue),
            "chunk draws",
            &self.indirect,
            &mut self.indirect_buffer,
        );
    }

    fn translucent_draws(&self) -> (u32, u64) {
        let mut draw_calls = 0;
        let mut quads = 0u64;
        for v in &self.visible {
            if let Some(s) = &self.slots[v.slot as usize] {
                for_each_run(
                    &s.face_counts[TRANSLUCENT],
                    layout_mask(TRANSLUCENT, v.mask(TRANSLUCENT)),
                    |_, len| {
                        draw_calls += 1;
                        quads += u64::from(len / 4);
                    },
                );
            }
        }
        (draw_calls, quads)
    }

    fn indirect_quads(&self) -> u64 {
        self.indirect
            .iter()
            .map(|draw| u64::from(draw.index_count / 6))
            .sum()
    }

    fn count_direct_draws(&self) -> (u32, u64) {
        let mut draw_calls = 0;
        let mut quads = 0u64;
        for v in &self.visible {
            if let Some(s) = &self.slots[v.slot as usize] {
                for (kind, counts) in s.face_counts.iter().enumerate() {
                    let mask = layout_mask(kind, v.mask(kind));
                    for_each_run(counts, mask, |_, len| {
                        draw_calls += 1;
                        quads += u64::from(len / 4);
                    });
                }
            }
        }
        (draw_calls, quads)
    }

    fn push_section_draws(&mut self, kind: usize, v: &Visible) {
        let Some(s) = &self.slots[v.slot as usize] else {
            return;
        };
        if s.counts[kind] == 0 {
            return;
        }
        if self.draw_groups[kind]
            .last()
            .is_none_or(|g| g.page != s.page)
        {
            self.draw_groups[kind].push(DrawGroup {
                page: s.page,
                offset: self.indirect.len() as u64 * INDIRECT_STRIDE,
                count: 0,
            });
        }
        let pass_start: u32 = s.counts[..kind].iter().sum();
        let mask = layout_mask(kind, v.mask(kind));
        for_each_run(&s.face_counts[kind], mask, |start, len| {
            self.indirect.push(DrawIndexedIndirect {
                index_count: len / 4 * 6,
                instance_count: 1,
                first_index: 0,
                base_vertex: (s.offset + pass_start + start) as i32,
                first_instance: v.slot,
            });
            if let Some(group) = self.draw_groups[kind].last_mut() {
                group.count += 1;
            }
        });
    }

    fn build_indirect(&mut self) -> u32 {
        self.indirect.clear();
        for groups in &mut self.draw_groups {
            groups.clear();
        }
        for kind in 0..TRANSLUCENT {
            for i in 0..self.by_page.len() {
                let v = self.by_page[i];
                self.push_section_draws(kind, &v);
            }
        }
        if !self.indirect.is_empty() {
            self.write_indirect();
        }

        self.draw_groups.iter().map(|g| g.len() as u32).sum()
    }

    pub fn draw_opaque(&self, pass: &mut wgpu::RenderPass<'_>) {
        profiling::scope!("world draw opaque");
        if self.culling_now {
            self.draw_culled(pass, 0..1, 0);
            return;
        }
        self.draw_kinds(pass, 0..1, self.multi_draw);
    }

    pub fn draw_cutout(&self, pass: &mut wgpu::RenderPass<'_>) {
        profiling::scope!("world draw cutout");
        if self.culling_now {
            self.draw_culled(pass, 1..2, 0);
            return;
        }
        self.draw_kinds(pass, 1..2, self.multi_draw);
    }

    pub fn draw_translucent(&self, pass: &mut wgpu::RenderPass<'_>) {
        profiling::scope!("world draw translucent");
        self.draw_kinds(pass, TRANSLUCENT..TRANSLUCENT + 1, false);
    }

    fn draw_kinds(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        kinds: std::ops::Range<usize>,
        batched: bool,
    ) {
        self.draw_kinds_with(pass, kinds, batched, None);
    }

    fn draw_kinds_with(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        kinds: std::ops::Range<usize>,
        batched: bool,
        look: Option<&PackTerrain<'_>>,
    ) {
        if self.visible.is_empty() {
            return;
        }
        pass.set_bind_group(look.map_or(0, |look| look.group), &self.bind_group, &[]);
        pass.set_index_buffer(self.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
        pass.set_vertex_buffer(1, self.section_ids.slice(..));
        if batched {
            let Some(indirect) = &self.indirect_buffer else {
                return;
            };
            for kind in kinds {
                self.set_look(pass, kind, look);
                for group in &self.draw_groups[kind] {
                    if group.count == 0 {
                        continue;
                    }
                    self.set_page(pass, group.page, look);
                    pass.multi_draw_indexed_indirect(indirect, group.offset, group.count);
                }
            }
            return;
        }
        for kind in kinds {
            self.set_look(pass, kind, look);
            let mut page = u32::MAX;
            let mut draw = |v: &Visible| {
                let Some(s) = &self.slots[v.slot as usize] else {
                    return;
                };
                if s.counts[kind] == 0 {
                    return;
                }
                if page != s.page {
                    page = s.page;
                    self.set_page(pass, page, look);
                }
                let pass_start: u32 = s.counts[..kind].iter().sum();
                let mask = layout_mask(kind, v.mask(kind));
                for_each_run(&s.face_counts[kind], mask, |start, len| {
                    pass.draw_indexed(
                        0..len / 4 * 6,
                        (s.offset + pass_start + start) as i32,
                        v.slot..v.slot + 1,
                    );
                });
            };
            if kind == TRANSLUCENT {
                self.visible.iter().rev().for_each(&mut draw);
            } else {
                self.by_page.iter().for_each(&mut draw);
            }
        }
    }

    pub fn sees(&self, pos: SectionPos) -> bool {
        let Some((frustum, shift)) = &self.view else {
            return true;
        };
        let min = Vec3::new(
            (pos.x * 16) as f32,
            (pos.y * 16) as f32,
            (pos.z * 16) as f32,
        );
        frustum.intersects_aabb(min - *shift, min + Vec3::splat(SECTION_EXTENT) - *shift)
            && !(self.occlusion_enabled && self.occlusion.known_hidden(pos))
    }

    pub fn view_turns(&self) -> u64 {
        self.view_turns
    }

    /// wgpu cannot check indirect draws on its noop backend.
    #[cfg(test)]
    pub(crate) fn draw_directly_for_tests(&mut self) {
        self.multi_draw = false;
    }

    #[cfg(test)]
    pub(crate) fn device_for_tests(&self) -> wgpu::Device {
        self.device.clone()
    }

    pub fn section_count(&self) -> usize {
        self.lookup.len()
    }

    pub fn contains_section(&self, pos: SectionPos) -> bool {
        self.lookup.contains_key(&pos)
    }

    pub fn resident_positions(&self) -> impl Iterator<Item = SectionPos> + '_ {
        self.slots.iter().flatten().map(|s| s.pos)
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec3;
    use mako_world::SectionPos;

    use super::*;
    use crate::occlusion::Connectivity;
    use crate::vertex::PackedVertex;

    fn renderer() -> WorldRenderer {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::NOOP,
            backend_options: wgpu::BackendOptions {
                noop: wgpu::NoopBackendOptions {
                    enable: true,
                    ..Default::default()
                },
                ..Default::default()
            },
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let (device, queue) =
            pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let queue = GatedQueue::new(queue, Default::default());
        let uniforms = FrameUniforms::new(&device);
        WorldRenderer::new(
            &device,
            &queue,
            &uniforms,
            &crate::checker_atlas(),
            wgpu::TextureFormat::Bgra8UnormSrgb,
            adapter.get_info().device_type,
            false,
        )
    }

    fn pos(x: i32) -> SectionPos {
        SectionPos { x, y: 0, z: 0 }
    }

    fn eye(x: i32) -> Vec3 {
        Vec3::new(x as f32 * 16.0 + 8.0, 8.0, 8.0)
    }

    fn empty(connectivity: Connectivity) -> SectionMesh {
        SectionMesh {
            connectivity,
            ..SectionMesh::default()
        }
    }

    fn reaches(r: &mut WorldRenderer, from: i32, target: i32) -> bool {
        r.occlusion.flood(eye(from)).unwrap().contains(pos(target))
    }

    #[test]
    fn integrated_gpus_cull_on_the_cpu_up_to_twelve_chunks_unless_forced() {
        assert!(!gpu_culling_for(None, true, Some(8)));
        assert!(!gpu_culling_for(None, true, Some(12)));
        assert!(gpu_culling_for(None, true, Some(13)));
        assert!(gpu_culling_for(None, true, None));
        assert!(gpu_culling_for(None, false, Some(8)));
        assert!(gpu_culling_for(Some(true), true, Some(8)));
        assert!(!gpu_culling_for(Some(false), false, Some(32)));
        assert_eq!(forced_gpu_culling(Some("0".into())), Some(false));
        assert_eq!(forced_gpu_culling(Some("1".into())), Some(true));
        assert_eq!(forced_gpu_culling(None), None);
    }

    #[test]
    fn far_section_origins_stay_exact_integers() {
        let section = SectionPos {
            x: 433344 / 16,
            y: 5,
            z: -433488 / 16,
        };
        let origin = section_origin(section, 77);
        let block = IVec3::new(origin[0] as i32, origin[1] as i32, origin[2] as i32);
        assert_eq!(block, IVec3::new(433344, 80, -433488));
        assert_eq!(origin[3], 77);
        let camera = IVec3::new(433357, 92, -433496);
        let relative = (block - camera).as_vec3() + Vec3::new(0.0625, 0.5, 15.9375);
        assert_eq!(relative, Vec3::new(-12.9375, -11.5, 23.9375));
    }

    #[test]
    fn solid_section_with_an_empty_mesh_keeps_blocking_until_it_is_unloaded() {
        let mut r = renderer();
        for x in -2..=4 {
            r.update_section(pos(x), empty(Connectivity::OPEN));
        }
        r.update_section(pos(1), empty(Connectivity::CLOSED));
        assert!(reaches(&mut r, 0, 1));
        assert!(!reaches(&mut r, 0, 2));
        assert_eq!(r.section_count(), 0);

        r.remove_section(pos(1));
        assert!(reaches(&mut r, 0, 2));
    }

    #[test]
    fn replacing_a_resident_mesh_by_an_empty_closed_one_keeps_the_entry() {
        let mut r = renderer();
        for x in -2..=4 {
            r.update_section(pos(x), empty(Connectivity::OPEN));
        }
        r.update_section(
            pos(1),
            SectionMesh {
                vertices: vec![
                    PackedVertex {
                        w0: 0,
                        w1: 0,
                        w2: 0
                    };
                    4
                ],
                counts: [4, 0, 0],
                face_counts: [[4, 0, 0, 0, 0, 0, 0], [0; 7], [0; 7]],
                connectivity: Connectivity::OPEN,
                tints: [0xFF_FFFF; crate::mesher::PALETTE_SIZE],
                bounds: crate::mesher::SECTION_BOUNDS,
                blocks: vec![1 << 4],
            },
        );
        assert_eq!(r.section_count(), 1);
        r.update_section(pos(1), empty(Connectivity::CLOSED));
        assert_eq!(r.section_count(), 0);
        assert!(!reaches(&mut r, 0, 2));
    }

    fn quad() -> SectionMesh {
        SectionMesh {
            vertices: vec![
                PackedVertex {
                    w0: 0,
                    w1: 0,
                    w2: 0
                };
                4
            ],
            counts: [4, 0, 0],
            face_counts: [[4, 0, 0, 0, 0, 0, 0], [0; 7], [0; 7]],
            connectivity: Connectivity::OPEN,
            tints: [0xFF_FFFF; crate::mesher::PALETTE_SIZE],
            bounds: crate::mesher::SECTION_BOUNDS,
            blocks: vec![2 << 4],
        }
    }

    #[test]
    fn gpu_culling_builds_its_shaders_and_tracks_translucent_sections() {
        let mut r = renderer();
        r.multi_draw = true;
        let mut cull = GpuCull::new(&r.device);
        let depth = r
            .device
            .create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width: 64,
                    height: 48,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        cull.set_depth(&depth, 64, 48);
        r.cull = Some(cull);
        let mut water = quad();
        water.counts = [4, 0, 4];
        water.vertices = vec![water.vertices[0]; 8];
        water.face_counts[2] = [4, 0, 0, 0, 0, 0, 0];
        r.update_section(pos(0), water.clone());
        r.update_section(pos(1), water);
        r.update_section(pos(2), quad());
        assert_eq!(r.translucent.len(), 2);
        let mut uniforms = FrameUniforms::new(&r.device);
        let eye = Vec3::new(8.0, 8.0, -40.0);
        let view = Mat4::perspective_rh(1.22, 16.0 / 9.0, 0.05, 2000.0)
            * Mat4::look_to_rh(eye, Vec3::Z, Vec3::Y);
        r.prepare(&mut uniforms, &view, eye);
        assert!(r.culls_on_gpu());
        let mut encoder = r.device.create_command_encoder(&Default::default());
        let _ = r.cull_early(&mut encoder);
        let _ = r.cull_late(&mut encoder);
        r.queue.raw().submit([encoder.finish()]);
        r.prepare(&mut uniforms, &view, eye);
        assert!(r.culls_on_gpu());
        assert!(!r.culls_this_frame());
        let moved = eye + Vec3::new(0.5, 0.0, 0.0);
        r.prepare(&mut uniforms, &view, moved);
        assert!(r.culls_this_frame());
        let listed = |r: &WorldRenderer| {
            r.cull.as_ref().map(|c| {
                let mut slots = c.listed(0).to_vec();
                slots.sort_unstable();
                slots
            })
        };
        assert_eq!(listed(&r), Some(vec![0, 1, 2]));
        r.remove_section(pos(0));
        assert_eq!(r.translucent, vec![1]);
        assert_eq!(r.translucent_at[1], 0);
        assert_eq!(listed(&r), Some(vec![1, 2]));
        r.update_section(pos(1), quad());
        assert_eq!(r.translucent, Vec::<u32>::new());
        assert_eq!(listed(&r).map(|l| l.len()), Some(2));
    }

    #[test]
    fn render_distance_is_a_square_of_chunks_around_the_eye() {
        let at = |x, z| SectionPos { x, y: 3, z };
        let eye = Vec3::new(-0.5, 70.0, 40.0);
        assert!(within_render_distance(at(-1, 2), eye, Some(0)));
        assert!(!within_render_distance(at(0, 2), eye, Some(0)));
        assert!(within_render_distance(at(-3, 4), eye, Some(2)));
        assert!(!within_render_distance(at(-4, 2), eye, Some(2)));
        assert!(!within_render_distance(at(-1, 5), eye, Some(2)));
        assert!(within_render_distance(at(i32::MAX, i32::MIN), eye, None));
    }

    #[test]
    fn integrated_gpus_get_smaller_vertex_pages() {
        let cap = 1u64 << 30;
        let integrated = vertex_page_len(wgpu::DeviceType::IntegratedGpu, cap);
        let discrete = vertex_page_len(wgpu::DeviceType::DiscreteGpu, cap);
        assert!(integrated < discrete);
        assert_eq!(integrated, PAGE_VERTICES_INTEGRATED);
        assert_eq!(discrete, PAGE_VERTICES);
        let tight = VERTEX_SIZE * 10_000;
        assert_eq!(
            vertex_page_len(wgpu::DeviceType::DiscreteGpu, tight),
            10_000
        );
    }

    #[test]
    fn sections_beyond_the_render_distance_are_not_drawn() {
        let mut r = renderer();
        for x in 0..6 {
            r.update_section(pos(x), quad());
        }
        let mut uniforms = FrameUniforms::new(&r.device);
        r.set_occlusion_culling(false);
        let view = Mat4::perspective_rh(1.2, 1.0, 0.05, 1000.0)
            * Mat4::look_to_rh(Vec3::new(-8.0, 8.0, 8.0), Vec3::X, Vec3::Y);
        r.prepare(&mut uniforms, &view, Vec3::new(-8.0, 8.0, 8.0));
        assert_eq!(r.stats().visible_sections, 6);
        r.set_render_distance(Some(2));
        assert_eq!(r.render_distance(), Some(2));
        r.prepare(&mut uniforms, &view, Vec3::new(-8.0, 8.0, 8.0));
        assert_eq!(r.stats().visible_sections, 2);
    }

    #[test]
    fn region_reach_matches_every_chunk_inside_it() {
        for eye in [
            Vec3::new(0.5, 70.0, 0.5),
            Vec3::new(-130.0, 70.0, 260.0),
            Vec3::new(1000.0, 70.0, -5.0),
        ] {
            for chunks in [Some(0), Some(3), Some(12), Some(64), None] {
                for rx in -12..12 {
                    for rz in -12..12 {
                        let inside: Vec<bool> = (0..REGION_CHUNKS)
                            .flat_map(|dx| (0..REGION_CHUNKS).map(move |dz| (dx, dz)))
                            .map(|(dx, dz)| {
                                let pos = SectionPos {
                                    x: rx * REGION_CHUNKS + dx,
                                    y: 4,
                                    z: rz * REGION_CHUNKS + dz,
                                };
                                within_render_distance(pos, eye, chunks)
                            })
                            .collect();
                        let expected = if inside.iter().all(|i| *i) {
                            Reach::Inside
                        } else if inside.iter().any(|i| *i) {
                            Reach::Partial
                        } else {
                            Reach::Outside
                        };
                        assert_eq!(region_reach((rx, rz), eye, chunks), expected);
                    }
                }
            }
        }
    }

    #[test]
    fn region_culling_keeps_exactly_the_sections_a_full_scan_keeps() {
        let mut r = renderer();
        r.set_occlusion_culling(false);
        let mut placed = Vec::new();
        for x in (-40..40).step_by(3) {
            for z in (-40..40).step_by(5) {
                let pos = SectionPos {
                    x,
                    y: (x + z).rem_euclid(6),
                    z,
                };
                r.update_section(pos, quad());
                placed.push(pos);
            }
        }
        for pos in placed.iter().step_by(7) {
            r.remove_section(*pos);
        }
        let mut uniforms = FrameUniforms::new(&r.device);
        let eye = Vec3::new(30.0, 40.0, -70.0);
        for (distance, forward) in [
            (Some(12), Vec3::X),
            (Some(30), Vec3::new(-1.0, -0.3, 1.0).normalize()),
            (None, Vec3::Z),
        ] {
            r.set_render_distance(distance);
            let view = Mat4::perspective_rh(1.2, 1.6, 0.05, 4000.0)
                * Mat4::look_to_rh(eye, forward, Vec3::Y);
            r.prepare(&mut uniforms, &view, eye);
            let frustum = Frustum::from_view_proj(&view);
            let expected = r
                .resident_positions()
                .filter(|pos| within_render_distance(*pos, eye, distance))
                .filter(|pos| {
                    let min = Vec3::new(pos.x as f32, pos.y as f32, pos.z as f32) * 16.0;
                    frustum.intersects_aabb(min, min + Vec3::splat(16.0))
                })
                .count();
            assert!(expected > 0);
            assert_eq!(r.stats().visible_sections as usize, expected);
            assert_eq!(r.stats().sections as usize, r.section_count());
            assert_eq!(r.stats().resident_vertices, 4 * r.section_count() as u64);
        }
        for pos in &placed {
            r.remove_section(*pos);
        }
        assert!(r.regions.is_empty());
        assert_eq!(r.resident_vertices, 0);
        assert_eq!(r.palettes.used(), 0);
    }

    #[test]
    #[ignore = "measurement, run with --release --ignored --nocapture"]
    fn prepare_cost_at_render_distance_64() {
        let mut r = renderer();
        r.multi_draw = true;
        r.set_render_distance(Some(64));
        let mut mesh = quad();
        mesh.vertices = vec![mesh.vertices[0]; 4 * 9];
        mesh.counts = [24, 8, 4];
        mesh.face_counts = [
            [4, 4, 4, 4, 4, 4, 0],
            [4, 0, 0, 0, 0, 0, 4],
            [4, 0, 0, 0, 0, 0, 0],
        ];
        for x in -64..=64 {
            for z in -64..=64 {
                for y in 2..7 {
                    r.update_section(SectionPos { x, y, z }, mesh.clone());
                }
            }
        }
        let mut uniforms = FrameUniforms::new(&r.device);
        let eye = Vec3::new(8.0, 90.0, 8.0);
        let frames = 200;
        let started = std::time::Instant::now();
        for i in 0..frames {
            let yaw = i as f32 * 0.01;
            let view = Mat4::perspective_rh(1.22, 16.0 / 9.0, 0.05, 2000.0)
                * Mat4::look_to_rh(eye, Vec3::new(yaw.cos(), -0.1, yaw.sin()), Vec3::Y);
            r.prepare(&mut uniforms, &view, eye);
        }
        let stats = r.stats();
        println!(
            "{} sections, {} visible, {} draws: prepare {:.0} us per frame",
            stats.sections,
            stats.visible_sections,
            r.indirect.len(),
            started.elapsed().as_secs_f64() * 1e6 / f64::from(frames)
        );
    }

    #[test]
    fn a_far_render_distance_reaches_far_sections() {
        let mut r = renderer();
        r.update_section(pos(0), empty(Connectivity::OPEN));
        r.update_section(pos(60), empty(Connectivity::OPEN));
        assert!(!reaches(&mut r, 0, 50));
        r.set_render_distance(Some(64));
        assert!(reaches(&mut r, 0, 50));
    }

    #[test]
    fn solid_draws_are_grouped_by_vertex_page() {
        let mut r = renderer();
        r.page_vertices = 8;
        r.multi_draw = true;
        r.set_occlusion_culling(false);
        for x in [0, 5, 1, 4, 2, 3] {
            r.update_section(pos(x), quad());
        }
        assert_eq!(r.pages.len(), 3);
        let mut uniforms = FrameUniforms::new(&r.device);
        let view = Mat4::perspective_rh(1.2, 1.0, 0.05, 1000.0)
            * Mat4::look_to_rh(Vec3::new(-8.0, 8.0, 8.0), Vec3::X, Vec3::Y);
        r.prepare(&mut uniforms, &view, Vec3::new(-8.0, 8.0, 8.0));
        assert_eq!(r.stats().visible_sections, 6);
        assert_eq!(r.stats().draw_calls, 6);
        assert_eq!(r.stats().draw_api_calls, 3);
    }

    #[test]
    fn translucent_sections_are_drawn_directly_from_back_to_front() {
        let mut r = renderer();
        r.page_vertices = 8;
        r.multi_draw = true;
        r.set_occlusion_culling(false);
        let water = || SectionMesh {
            counts: [0, 0, 4],
            face_counts: [[0; 7], [0; 7], [4, 0, 0, 0, 0, 0, 0]],
            ..quad()
        };
        for x in [0, 5, 1, 4] {
            r.update_section(pos(x), water());
        }
        r.update_section(pos(2), quad());
        let mut uniforms = FrameUniforms::new(&r.device);
        let view = Mat4::perspective_rh(1.2, 1.0, 0.05, 1000.0)
            * Mat4::look_to_rh(Vec3::new(-8.0, 8.0, 8.0), Vec3::X, Vec3::Y);
        r.prepare(&mut uniforms, &view, Vec3::new(-8.0, 8.0, 8.0));
        assert_eq!(r.stats().visible_sections, 5);
        assert!(r.draw_groups[TRANSLUCENT].is_empty());
        assert!(r.indirect.iter().all(|draw| draw.index_count == 6));
        assert_eq!(r.indirect.len(), 1);
        assert_eq!(r.stats().draw_calls, 1 + 4);
        assert_eq!(r.stats().draw_api_calls, 1 + 4);
        assert_eq!(r.stats().drawn_quads, 5);
    }

    #[test]
    fn pack_resources_are_opt_in_and_released() {
        let mut r = renderer();
        r.update_section(pos(0), quad());
        assert!(r.translucent_depth.get().is_none());
        assert!(r.pages[0].entities.is_none());
        assert_eq!(r.entity_scratch.capacity(), 0);
        r.set_entity_table(Some(vec![42; 64].into_boxed_slice()));
        assert!(r.pages[0].entities.is_some());
        r.update_section(pos(1), quad());
        assert_eq!(r.entity_scratch, [42; 4]);
        r.clear_pack_resources();
        assert!(r.pages[0].entities.is_none());
        assert_eq!(r.entity_scratch.capacity(), 0);
        assert!(!r.needs_block_ids());
    }

    #[test]
    fn shadows_come_from_sections_the_camera_does_not_see() {
        let mut r = renderer();
        let mut uniforms = FrameUniforms::new(&r.device);
        for x in [-3, 0, 3, 40] {
            r.update_section(pos(x), quad());
        }
        let eye = eye(0);
        let look = Mat4::look_to_rh(eye, Vec3::X, Vec3::Y);
        let camera = Mat4::perspective_rh(1.0, 1.0, 0.05, 1000.0) * look;
        r.set_relative_view(Some(RelativeView {
            view_proj: camera,
            origin: IVec3::ZERO,
            eye,
        }));
        r.prepare(&mut uniforms, &camera, eye);
        let down = Mat4::look_to_rh(eye + Vec3::Y * 100.0, Vec3::NEG_Y, Vec3::Z);
        let light = Mat4::orthographic_rh(-100.0, 100.0, -100.0, 100.0, 0.05, 256.0) * down;
        let mut found = |reach| {
            r.prepare_shadow(&light, reach);
            assert_eq!(r.shadow.draws.len(), r.shadow.slots.len());
            r.shadow.slots.len()
        };
        // Also the one behind the camera, but not the one outside of the light's box.
        assert_eq!(found(None), 3);
        assert_eq!(found(Some(20.0)), 1);
        assert_eq!(found(None), 3);
    }

    #[test]
    fn terrain_settings_clamp_and_rebuild_without_panicking() {
        let mut r = renderer();
        assert_eq!(r.terrain_settings(), TerrainSettings::default());
        r.set_terrain_settings(TerrainSettings {
            smooth_lighting: 9,
            mipmap_levels: 9,
            fancy: false,
            alternate_blocks: false,
        });
        let s = r.terrain_settings();
        assert_eq!(s.smooth_lighting, 2);
        assert_eq!(s.mipmap_levels, 4);
        assert!(!s.fancy);
        r.set_terrain_settings(TerrainSettings {
            mipmap_levels: 0,
            ..s
        });
        r.set_terrain_settings(TerrainSettings {
            mipmap_levels: 4,
            fancy: true,
            ..s
        });
        r.set_terrain_settings(r.terrain_settings());
    }

    #[test]
    fn shader_tile_table_matches_the_cpu_table() {
        let src = include_str!("shader.wgsl");
        assert!(src.contains(&format!("array<vec4<f32>, {MAX_TILES}>")));
        assert!(src.contains("var<storage, read> statics"));
        assert_eq!(MAX_TILES, 1 << 12);
    }

    #[test]
    fn fast_mode_points_leaves_at_the_opaque_tiles() {
        let atlas = crate::checker_atlas();
        let tables = render_tables();
        let leaf = tables.texture_id("leaves_oak").unwrap() as usize;
        let fancy = tile_table(&atlas, true);
        let fast = tile_table(&atlas, false);
        let cutout = atlas.tiles["leaves_oak"];
        let opaque = atlas.tiles["leaves_oak_opaque"];
        assert_eq!(fancy[leaf], [cutout.u0, cutout.v0, cutout.u1, cutout.v1]);
        assert_eq!(fast[leaf], [opaque.u0, opaque.v0, opaque.u1, opaque.v1]);
        assert_ne!(fancy[leaf], fast[leaf]);
    }
}
