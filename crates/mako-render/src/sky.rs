use std::f32::consts::TAU;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use glam::{DMat4, DVec2, DVec3, Mat4, Vec3};
use mako_assets::Image;

use crate::custom_sky::{
    self, Blend, BuiltinSky, CustomSkyLook, LayerProps, MAX_LAYERS, PackLayer, SkyPreview,
    SkySource,
};
use crate::daylight::{
    Dimension, Environment, Glow, SkyState, horizon_glow, moon_phase, star_brightness,
};
use crate::deferred::Deferred;
use crate::frame_uniforms::{FrameUniforms, Slot, slot_binding};
use crate::queue_gate::GatedQueue;
use crate::stars::STARS;

const STANDING_EYE_HEIGHT: f32 = 1.62;
const BODY_DISTANCE: f32 = 100.0;
/// Half the width of the sun and moon pictures. Measured on the real 1.8.9 and 1.21.11 clients:
/// looking straight up at FOV 70, the white core (8 of the 32 texels) covers 15 and 10 units.
const SUN_HALF: f32 = 30.0;
const MOON_HALF: f32 = 20.0;
const GLOW_SEGMENTS: usize = 16;
const GLOW_RADIUS: f32 = 120.0;
const GLOW_BULGE: f32 = 40.0;
/// 1.21.11's sky is two planes, fitted on real frames (`1.21.11-shots-normalworld-sky`): eight
/// sides, the sky colour above and black below, its fog growing in a straight line from the middle
/// to the corners and full at the render distance (measured at 4, 8, 16 and 24 chunks). The upper
/// one's corners are 32 times as far out as it is high, the dark one's 128 times, though its fog is
/// the upper one's.
const FAN_SEGMENTS: usize = 8;
const FAN_RADIUS: f32 = 512.0;
const FAN_FOG_HEIGHT: f32 = 16.0;
const UPPER_HEIGHT: f32 = 16.0;
const DARK_HEIGHT: f32 = -4.0;
const MOON_COLUMNS: u32 = 4;
const MOON_ROWS: u32 = 2;

const PLANE_START: usize = 0;
const PLANE_VERTICES: usize = 3;
const STAR_START: usize = PLANE_START + PLANE_VERTICES;
const STAR_VERTICES: usize = STARS.len() * 6;
const SUN_START: usize = STAR_START + STAR_VERTICES;
const MOON_START: usize = SUN_START + 6;
const GLOW_START: usize = MOON_START + 6;
const GLOW_VERTICES: usize = GLOW_SEGMENTS * 3;
const PREVIEW_GLOW_START: usize = GLOW_START + GLOW_VERTICES;
const PREVIEW_MOON_START: usize = PREVIEW_GLOW_START + GLOW_VERTICES;
const DARK_START: usize = PREVIEW_MOON_START + 6;
const UPPER_START: usize = DARK_START + FAN_VERTICES;
const FAN_VERTICES: usize = FAN_SEGMENTS * 3;
const TOTAL_VERTICES: usize = UPPER_START + FAN_VERTICES;
const LAYER_STRIDE: u64 = 256;
const LAYER_SIZE: u64 = 80;
const BUILTIN: usize = usize::MAX;
const BUILTIN_EDGE: u32 = 256;
const BUILTIN_TURN_SECONDS: f32 = 1200.0;
const PREVIEW_SLOT: usize = MAX_LAYERS;
const PREVIEW_CHUNKS: u32 = 12;
const PREVIEW_PITCH_DEGREES: f32 = 28.0;
const PREVIEW_FOV_DEGREES: f32 = 70.0;
const PREVIEW_NEAR: f32 = 0.1;
const PREVIEW_FAR: f32 = 4000.0;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct SkyVertex {
    pos: [f32; 3],
    uv: [f32; 2],
    color: [f32; 4],
}

const VERTEX_SIZE: u64 = std::mem::size_of::<SkyVertex>() as u64;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct SkyUniform {
    view_proj: [[f32; 4]; 4],
    origin: [[f32; 4]; 3],
    ray: [[f32; 4]; 3],
    celestial: [[f32; 4]; 4],
    sky: [f32; 4],
    fog: [f32; 4],
    void_color: [f32; 4],
    params: [f32; 4],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct LayerUniform {
    rotation: [[f32; 4]; 4],
    params: [f32; 4],
    pad: [[f32; 4]; 11],
}

fn layer_uniform(rotation: Mat4, fade: f32, blend: Blend, brightness: f32) -> LayerUniform {
    LayerUniform {
        rotation: rotation.to_cols_array_2d(),
        params: [fade, blend.index() as f32, brightness, 0.0],
        pad: [[0.0; 4]; 11],
    }
}

struct SkyLayer {
    props: LayerProps,
    group: wgpu::BindGroup,
    preview: wgpu::BindGroup,
}

struct PreviewDraw {
    rect: [u32; 4],
    draws: [(usize, Blend); MAX_LAYERS],
    draw_count: usize,
    has_glow: bool,
    has_stars: bool,
    show_sun: bool,
    show_moon: bool,
}

/// Where the sun, the moon and the stars stand. Frames of the real 1.8.9 client show them
/// around a point an eye height below the eye (stars within 0.05 degrees of the 1.21.11 ones,
/// the low sun within 0.05 degrees); 1.21.11 shows them by direction alone, also while sneaking.
fn celestial_matrix(env: &Environment) -> Mat4 {
    let turn = Mat4::from_rotation_z(TAU * env.angle);
    if env.modern_sky {
        turn
    } else {
        Mat4::from_translation(Vec3::new(0.0, -STANDING_EYE_HEIGHT, 0.0)) * turn
    }
}

const RAY_DEPTH: f64 = 0.5;

struct PlaneRays {
    origin: [[f32; 4]; 3],
    ray: [[f32; 4]; 3],
}

fn unproject_exact(inverse: &DMat4, ndc: DVec2, depth: f64) -> DVec3 {
    let h = *inverse * ndc.extend(depth).extend(1.0);
    h.truncate() / h.w
}

fn affine_in_ndc(at: impl Fn(DVec2) -> DVec3) -> [[f32; 4]; 3] {
    let c = at(DVec2::ZERO);
    let x = at(DVec2::X) - c;
    let y = at(DVec2::Y) - c;
    let row = |v: DVec3| [v.x as f32, v.y as f32, v.z as f32, 0.0];
    [row(x), row(y), row(c)]
}

fn plane_rays(view_proj: &Mat4) -> PlaneRays {
    let inverse = view_proj.as_dmat4().inverse();
    PlaneRays {
        origin: affine_in_ndc(|ndc| unproject_exact(&inverse, ndc, 0.0)),
        ray: affine_in_ndc(|ndc| {
            unproject_exact(&inverse, ndc, RAY_DEPTH) - unproject_exact(&inverse, ndc, 0.0)
        }),
    }
}

fn sky_uniform(view_proj: &Mat4, env: &Environment, stars: f32) -> SkyUniform {
    let rays = plane_rays(view_proj);
    SkyUniform {
        view_proj: view_proj.to_cols_array_2d(),
        origin: rays.origin,
        ray: rays.ray,
        celestial: celestial_matrix(env).to_cols_array_2d(),
        sky: [env.sky[0], env.sky[1], env.sky[2], 1.0],
        fog: [env.fog[0], env.fog[1], env.fog[2], 1.0],
        void_color: if env.void_plane && !env.modern_sky {
            [
                env.sky[0] * 0.2 + 0.04,
                env.sky[1] * 0.2 + 0.04,
                env.sky[2] * 0.6 + 0.1,
                1.0,
            ]
        } else {
            [env.fog[0], env.fog[1], env.fog[2], 1.0]
        },
        params: [stars, env.far, env.body_alpha(), env.void_drop],
    }
}

fn preview_ticks(sky: BuiltinSky) -> f64 {
    match sky {
        BuiltinSky::Nebula => 16_080.0,
        BuiltinSky::Sunset => 12_480.0,
        BuiltinSky::Clean => 9_960.0,
    }
}

fn preview_forward(angle: f32) -> Vec3 {
    let (sin, cos) = (TAU * angle).sin_cos();
    let side = if cos > 0.0 { -sin } else { sin };
    let east = if side > 0.0 { 1.0 } else { -1.0 };
    let pitch = PREVIEW_PITCH_DEGREES.to_radians();
    Vec3::new(east * pitch.cos(), pitch.sin(), 0.0)
}

fn preview_view_proj(angle: f32, aspect: f32) -> Mat4 {
    Mat4::perspective_rh(
        PREVIEW_FOV_DEGREES.to_radians(),
        aspect.max(0.1),
        PREVIEW_NEAR,
        PREVIEW_FAR,
    ) * Mat4::look_to_rh(Vec3::ZERO, preview_forward(angle), Vec3::Y)
}

fn clamp_rect([x, y, w, h]: [u32; 4], (width, height): (u32, u32)) -> Option<[u32; 4]> {
    if x >= width || y >= height {
        return None;
    }
    let (w, h) = (w.min(width - x), h.min(height - y));
    (w > 0 && h > 0).then_some([x, y, w, h])
}

fn builtin_slot(sky: BuiltinSky) -> usize {
    match sky {
        BuiltinSky::Nebula => 0,
        BuiltinSky::Sunset => 1,
        BuiltinSky::Clean => 2,
    }
}

const BLANK: SkyVertex = SkyVertex {
    pos: [0.0; 3],
    uv: [0.0; 2],
    color: [0.0; 4],
};

fn quad(points: [[f32; 3]; 4], uvs: [[f32; 2]; 4], color: [f32; 4]) -> [SkyVertex; 6] {
    let v = |i: usize| SkyVertex {
        pos: points[i],
        uv: uvs[i],
        color,
    };
    [v(0), v(1), v(2), v(0), v(2), v(3)]
}

fn plane_vertices() -> [SkyVertex; PLANE_VERTICES] {
    let corner = |x: f32, y: f32| SkyVertex {
        pos: [x, y, 0.0],
        uv: [0.0; 2],
        color: [0.0; 4],
    };
    [corner(-1.0, -1.0), corner(3.0, -1.0), corner(-1.0, 3.0)]
}

fn star_vertices() -> Vec<SkyVertex> {
    let mut out = Vec::with_capacity(STAR_VERTICES);
    for (index, &[x, y, z, half]) in STARS.iter().enumerate() {
        let dir = Vec3::new(f32::from(x), f32::from(y), f32::from(z)).normalize();
        let helper = if dir.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
        let side = dir.cross(helper).normalize();
        let top = dir.cross(side);
        let size = f32::from(half) * 1e-4;
        // The squares are a pixel or two wide, too small to measure how each one is turned.
        let (sin, cos) = (index as f32 * 2.4).sin_cos();
        let a = (side * cos + top * sin) * size;
        let b = (top * cos - side * sin) * size;
        let center = dir * BODY_DISTANCE;
        out.extend_from_slice(&quad(
            [
                (center - a - b).to_array(),
                (center + a - b).to_array(),
                (center + a + b).to_array(),
                (center - a + b).to_array(),
            ],
            [[0.0; 2]; 4],
            [1.0; 4],
        ));
    }
    out
}

fn body_quad(y: f32, half: f32, rect: [f32; 4]) -> [SkyVertex; 6] {
    let [u0, v0, u1, v1] = rect;
    let corner = |x: f32, z: f32| {
        let u = u0 + (u1 - u0) * (z + half) / (2.0 * half);
        let v = v0 + (v1 - v0) * (half - x) / (2.0 * half);
        ([x, y, z], [u, v])
    };
    let c = [
        corner(-half, -half),
        corner(half, -half),
        corner(half, half),
        corner(-half, half),
    ];
    quad(
        [c[0].0, c[1].0, c[2].0, c[3].0],
        [c[0].1, c[1].1, c[2].1, c[3].1],
        [1.0; 4],
    )
}

fn moon_rect(phase: u32) -> [f32; 4] {
    let (column, row) = (phase % MOON_COLUMNS, phase / MOON_COLUMNS % MOON_ROWS);
    [
        column as f32 / MOON_COLUMNS as f32,
        row as f32 / MOON_ROWS as f32,
        (column + 1) as f32 / MOON_COLUMNS as f32,
        (row + 1) as f32 / MOON_ROWS as f32,
    ]
}

fn glow_vertices(color: [f32; 3], alpha: f32, east: bool) -> [SkyVertex; GLOW_VERTICES] {
    let side = if east { 1.0 } else { -1.0 };
    let center = SkyVertex {
        pos: [side * BODY_DISTANCE, 0.0, 0.0],
        uv: [0.0; 2],
        color: [color[0], color[1], color[2], alpha],
    };
    let ring = |i: usize| {
        let angle = TAU * (i % GLOW_SEGMENTS) as f32 / GLOW_SEGMENTS as f32;
        let (sin, cos) = angle.sin_cos();
        SkyVertex {
            pos: [
                side * cos * GLOW_RADIUS,
                cos * GLOW_BULGE * alpha,
                -side * sin * GLOW_RADIUS,
            ],
            uv: [0.0; 2],
            color: [color[0], color[1], color[2], 0.0],
        }
    };
    let mut out = [BLANK; GLOW_VERTICES];
    for i in 0..GLOW_SEGMENTS {
        out[i * 3] = center;
        out[i * 3 + 1] = ring(i);
        out[i * 3 + 2] = ring(i + 1);
    }
    out
}

fn fan_vertices(height: f32, shade: f32) -> [SkyVertex; FAN_VERTICES] {
    let vertex = |x: f32, z: f32| SkyVertex {
        pos: [x, height, z],
        uv: [Vec3::new(x, FAN_FOG_HEIGHT, z).length(), 0.0],
        color: [shade, shade, shade, 1.0],
    };
    let corner = |i: usize| {
        let (sin, cos) = (TAU * (i % FAN_SEGMENTS) as f32 / FAN_SEGMENTS as f32).sin_cos();
        vertex(cos * FAN_RADIUS, sin * FAN_RADIUS)
    };
    let mut out = [BLANK; FAN_VERTICES];
    for i in 0..FAN_SEGMENTS {
        out[i * 3] = vertex(0.0, 0.0);
        out[i * 3 + 1] = corner(i);
        out[i * 3 + 2] = corner(i + 1);
    }
    out
}

pub(crate) fn body_texture(
    device: &wgpu::Device,
    queue: &GatedQueue,
    label: &str,
    image: &Image,
) -> wgpu::TextureView {
    let extent = wgpu::Extent3d {
        width: image.width,
        height: image.height,
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        texture.as_image_copy(),
        &image.rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(image.width * 4),
            rows_per_image: Some(image.height),
        },
        extent,
    );
    texture.create_view(&Default::default())
}

pub(crate) fn valid_image(image: &Image, columns: u32, rows: u32) -> bool {
    image.width > 0
        && image.height > 0
        && image.width.is_multiple_of(columns)
        && image.height.is_multiple_of(rows)
        && (image.width as usize)
            .checked_mul(image.height as usize)
            .and_then(|n| n.checked_mul(4))
            == Some(image.rgba.len())
}

struct Pipelines {
    plane: wgpu::RenderPipeline,
    fan: wgpu::RenderPipeline,
    glow: wgpu::RenderPipeline,
    stars: wgpu::RenderPipeline,
    body: wgpu::RenderPipeline,
    layers: [wgpu::RenderPipeline; Blend::COUNT],
}

struct DepthPipelines {
    always: Pipelines,
    behind: Pipelines,
}

/// The vertices the sky pipelines take.
pub(crate) const SKY_VERTICES: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: VERTEX_SIZE,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Float32x4],
};

/// The parts of the sky, in the order they are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SkyPart {
    /// The sky itself and the glow at the horizon.
    Base,
    /// The Custom sky mod.
    Layers,
    Stars,
    Sun,
    Moon,
}

impl SkyPart {
    pub(crate) const ALL: [Self; 5] =
        [Self::Base, Self::Layers, Self::Stars, Self::Sun, Self::Moon];
}

/// Half the width of the two sky planes a shader pack gets, and of one of their tiles.
const PACK_PLANE_HALF: i32 = 384;
const PACK_PLANE_TILE: i32 = 64;

/// The planes above (y = 1) and below (y = -1) the eye. The shader moves them to their heights.
fn pack_plane_vertices() -> Vec<SkyVertex> {
    let mut out = Vec::new();
    let tiles = PACK_PLANE_HALF / PACK_PLANE_TILE;
    for y in [1.0, -1.0] {
        for (x, z) in (-tiles..tiles).flat_map(|x| (-tiles..tiles).map(move |z| (x, z))) {
            let corner = |dx: i32, dz: i32| {
                let at = |tile: i32| (tile * PACK_PLANE_TILE) as f32;
                [at(x + dx), y, at(z + dz)]
            };
            let points = [corner(0, 0), corner(1, 0), corner(1, 1), corner(0, 1)];
            out.extend_from_slice(&quad(points, [[0.0; 2]; 4], [1.0; 4]));
        }
    }
    out
}

pub struct SkyRenderer {
    device: wgpu::Device,
    queue: GatedQueue,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    vertices: wgpu::Buffer,
    /// Made when a shader pack first draws the sky.
    pack_planes: Option<(wgpu::Buffer, u32)>,
    body_views: [wgpu::TextureView; 2],
    sun_group: wgpu::BindGroup,
    moon_group: wgpu::BindGroup,
    preview_uniform: wgpu::Buffer,
    preview_sun_group: wgpu::BindGroup,
    preview_moon_group: wgpu::BindGroup,
    pipelines: Deferred<DepthPipelines>,
    has_bodies: bool,
    moon_phase_uploaded: Option<u32>,
    active: bool,
    has_upper: bool,
    has_dark: bool,
    has_glow: bool,
    has_stars: bool,
    linear: wgpu::Sampler,
    layer_uniforms: wgpu::Buffer,
    layer_groups: Vec<wgpu::BindGroup>,
    pack: Vec<SkyLayer>,
    builtin_views: [Option<wgpu::TextureView>; 3],
    builtin: Option<(BuiltinSky, wgpu::BindGroup)>,
    preview_builtin: Option<(BuiltinSky, wgpu::BindGroup)>,
    preview: Option<PreviewDraw>,
    preview_moon_phase: Option<u32>,
    look: Option<CustomSkyLook>,
    shown: [f32; MAX_LAYERS],
    draws: [(usize, Blend); MAX_LAYERS],
    draw_count: usize,
    last_seconds: Option<f32>,
    show_sun: bool,
    show_moon: bool,
}

impl SkyRenderer {
    pub fn new(
        device: &wgpu::Device,
        queue: &GatedQueue,
        uniforms: &FrameUniforms,
        color_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
    ) -> Self {
        let uniform = uniforms.buffer().clone();
        let vertices = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sky vertices"),
            size: TOTAL_VERTICES as u64 * VERTEX_SIZE,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(
            &vertices,
            PLANE_START as u64 * VERTEX_SIZE,
            bytemuck::cast_slice(&plane_vertices()),
        );
        queue.write_buffer(
            &vertices,
            STAR_START as u64 * VERTEX_SIZE,
            bytemuck::cast_slice(&star_vertices()),
        );
        queue.write_buffer(
            &vertices,
            SUN_START as u64 * VERTEX_SIZE,
            bytemuck::cast_slice(&body_quad(BODY_DISTANCE, SUN_HALF, [0.0, 0.0, 1.0, 1.0])),
        );
        queue.write_buffer(
            &vertices,
            DARK_START as u64 * VERTEX_SIZE,
            bytemuck::cast_slice(&[
                fan_vertices(DARK_HEIGHT, 0.0),
                fan_vertices(UPPER_HEIGHT, 1.0),
            ]),
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("sky bodies"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sky"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let blank = Image {
            width: 1,
            height: 1,
            rgba: vec![0; 4],
        };
        let preview_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sky preview"),
            size: std::mem::size_of::<SkyUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let blank_view = body_texture(device, queue, "sky body", &blank);
        let sun_group = Self::group(device, &layout, &uniform, &sampler, &blank_view);
        let moon_group = Self::group(device, &layout, &uniform, &sampler, &blank_view);
        let preview_sun_group =
            Self::preview_group(device, &layout, &preview_uniform, &sampler, &blank_view);
        let preview_moon_group =
            Self::preview_group(device, &layout, &preview_uniform, &sampler, &blank_view);
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sky"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let layer_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sky layer"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(LAYER_SIZE),
                },
                count: None,
            }],
        });
        let layer_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("sky layer"),
                bind_group_layouts: &[Some(&layout), Some(&layer_layout)],
                immediate_size: 0,
            });
        let layer_uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sky layers"),
            size: 2 * MAX_LAYERS as u64 * LAYER_STRIDE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layer_groups = (0..2 * MAX_LAYERS as u64)
            .map(|slot| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("sky layer"),
                    layout: &layer_layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &layer_uniforms,
                            offset: slot * LAYER_STRIDE,
                            size: wgpu::BufferSize::new(LAYER_SIZE),
                        }),
                    }],
                })
            })
            .collect();
        let linear = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("custom sky"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let pipelines = {
            let device = device.clone();
            Deferred::now(move || {
                let shader = device.create_shader_module(wgpu::include_wgsl!("sky.wgsl"));
                let make = |layout: &wgpu::PipelineLayout,
                            label: &str,
                            vertex: &str,
                            fragment: &str,
                            blend: Option<wgpu::BlendState>,
                            compare: wgpu::CompareFunction| {
                    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                        label: Some(label),
                        layout: Some(layout),
                        vertex: wgpu::VertexState {
                            module: &shader,
                            entry_point: Some(vertex),
                            compilation_options: Default::default(),
                            buffers: &[Some(SKY_VERTICES)],
                        },
                        primitive: Default::default(),
                        depth_stencil: Some(wgpu::DepthStencilState {
                            format: depth_format,
                            depth_write_enabled: Some(false),
                            depth_compare: Some(compare),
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
                                write_mask: wgpu::ColorWrites::ALL,
                            })],
                        }),
                        multiview_mask: None,
                        cache: None,
                    })
                };
                let additive = wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::SrcAlpha,
                        dst_factor: wgpu::BlendFactor::One,
                        operation: wgpu::BlendOperation::Add,
                    },
                    alpha: wgpu::BlendComponent::OVER,
                };
                let pipelines = |compare| Pipelines {
                    plane: make(
                        &pipeline_layout,
                        "sky plane",
                        "vs_plane",
                        "fs_plane",
                        None,
                        compare,
                    ),
                    fan: make(
                        &pipeline_layout,
                        "sky fan",
                        "vs_flat",
                        "fs_fan",
                        None,
                        compare,
                    ),
                    glow: make(
                        &pipeline_layout,
                        "sky glow",
                        "vs_flat",
                        "fs_color",
                        Some(wgpu::BlendState::ALPHA_BLENDING),
                        compare,
                    ),
                    stars: make(
                        &pipeline_layout,
                        "stars",
                        "vs_celestial",
                        "fs_star",
                        Some(additive),
                        compare,
                    ),
                    body: make(
                        &pipeline_layout,
                        "sun and moon",
                        "vs_celestial",
                        "fs_body",
                        Some(additive),
                        compare,
                    ),
                    layers: Blend::ALL.map(|blend| {
                        make(
                            &layer_pipeline_layout,
                            "custom sky layer",
                            "vs_plane",
                            "fs_layer",
                            Some(blend.state()),
                            compare,
                        )
                    }),
                };
                DepthPipelines {
                    always: pipelines(wgpu::CompareFunction::Always),
                    behind: pipelines(wgpu::CompareFunction::LessEqual),
                }
            })
        };
        Self {
            device: device.clone(),
            queue: queue.clone(),
            pipelines,
            layout,
            sampler,
            uniform,
            vertices,
            pack_planes: None,
            body_views: [blank_view.clone(), blank_view],
            sun_group,
            moon_group,
            preview_uniform,
            preview_sun_group,
            preview_moon_group,
            has_bodies: false,
            moon_phase_uploaded: None,
            active: false,
            has_upper: false,
            has_dark: false,
            has_glow: false,
            has_stars: false,
            linear,
            layer_uniforms,
            layer_groups,
            pack: Vec::new(),
            builtin_views: [None, None, None],
            builtin: None,
            preview_builtin: None,
            preview: None,
            preview_moon_phase: None,
            look: None,
            shown: [0.0; MAX_LAYERS],
            draws: [(0, Blend::Add); MAX_LAYERS],
            draw_count: 0,
            last_seconds: None,
            show_sun: true,
            show_moon: true,
        }
    }

    fn group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniform: &wgpu::Buffer,
        sampler: &wgpu::Sampler,
        view: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        Self::group_with(
            device,
            layout,
            slot_binding(uniform, Slot::Sky, std::mem::size_of::<SkyUniform>() as u64),
            sampler,
            view,
        )
    }

    fn preview_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniform: &wgpu::Buffer,
        sampler: &wgpu::Sampler,
        view: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        Self::group_with(device, layout, uniform.as_entire_binding(), sampler, view)
    }

    fn group_with(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniform: wgpu::BindingResource<'_>,
        sampler: &wgpu::Sampler,
        view: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sky"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform,
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        })
    }

    pub fn set_textures(&mut self, sun: &Image, moon: &Image) -> bool {
        if !valid_image(sun, 1, 1) || !valid_image(moon, MOON_COLUMNS, MOON_ROWS) {
            return false;
        }
        let sun_view = body_texture(&self.device, &self.queue, "sun", sun);
        let moon_view = body_texture(&self.device, &self.queue, "moon phases", moon);
        self.sun_group = Self::group(
            &self.device,
            &self.layout,
            &self.uniform,
            &self.sampler,
            &sun_view,
        );
        self.moon_group = Self::group(
            &self.device,
            &self.layout,
            &self.uniform,
            &self.sampler,
            &moon_view,
        );
        self.preview_sun_group = Self::preview_group(
            &self.device,
            &self.layout,
            &self.preview_uniform,
            &self.sampler,
            &sun_view,
        );
        self.preview_moon_group = Self::preview_group(
            &self.device,
            &self.layout,
            &self.preview_uniform,
            &self.sampler,
            &moon_view,
        );
        self.body_views = [sun_view, moon_view];
        self.has_bodies = true;
        self.moon_phase_uploaded = None;
        self.preview_moon_phase = None;
        true
    }

    pub fn set_pack_layers(&mut self, layers: &[PackLayer]) {
        let mut views: Vec<(&Arc<mako_assets::Image>, wgpu::TextureView)> = Vec::new();
        let mut pack = Vec::new();
        for layer in layers.iter().take(MAX_LAYERS) {
            if !custom_sky::valid_cube(&layer.image) {
                continue;
            }
            let view = match views
                .iter()
                .find(|(image, _)| Arc::ptr_eq(image, &layer.image))
            {
                Some((_, view)) => view.clone(),
                None => {
                    let view = body_texture(&self.device, &self.queue, "custom sky", &layer.image);
                    views.push((&layer.image, view.clone()));
                    view
                }
            };
            pack.push(SkyLayer {
                props: layer.props.clone(),
                group: Self::group(
                    &self.device,
                    &self.layout,
                    &self.uniform,
                    &self.linear,
                    &view,
                ),
                preview: Self::preview_group(
                    &self.device,
                    &self.layout,
                    &self.preview_uniform,
                    &self.linear,
                    &view,
                ),
            });
        }
        self.pack = pack;
        self.last_seconds = None;
    }

    pub fn set_custom(&mut self, look: Option<CustomSkyLook>) {
        if let Some(CustomSkyLook {
            source: SkySource::Builtin(kind),
            ..
        }) = look
            && self.builtin.as_ref().is_none_or(|(have, _)| *have != kind)
        {
            let view = self.builtin_view(kind);
            let group = Self::group(
                &self.device,
                &self.layout,
                &self.uniform,
                &self.linear,
                &view,
            );
            self.builtin = Some((kind, group));
        }
        if self.look.map(|l| l.source) != look.map(|l| l.source) {
            self.last_seconds = None;
        }
        self.look = look;
    }

    fn builtin_view(&mut self, kind: BuiltinSky) -> wgpu::TextureView {
        let (device, queue) = (&self.device, &self.queue);
        self.builtin_views[builtin_slot(kind)]
            .get_or_insert_with(|| {
                let image = custom_sky::builtin_image(kind, BUILTIN_EDGE);
                body_texture(device, queue, "built-in sky", &image)
            })
            .clone()
    }

    pub fn has_preview(&self) -> bool {
        self.preview.is_some()
    }

    pub fn prepare_preview(
        &mut self,
        preview: Option<SkyPreview>,
        world_time: f64,
        seconds: f32,
        target: (u32, u32),
    ) {
        self.preview = None;
        let Some(SkyPreview { rect, look }) = preview else {
            return;
        };
        let Some(rect) = clamp_rect(rect, target) else {
            return;
        };
        let time = match look.source {
            SkySource::Builtin(kind) => preview_ticks(kind),
            SkySource::Pack => world_time,
        };
        let env = Environment::new(
            SkyState {
                time,
                ..SkyState::default()
            },
            Some(PREVIEW_CHUNKS),
        );
        let view_proj = preview_view_proj(env.angle, rect[2] as f32 / rect[3] as f32);
        let stars = star_brightness(env.angle);
        self.queue.write_buffer(
            &self.preview_uniform,
            0,
            bytemuck::bytes_of(&sky_uniform(&view_proj, &env, stars)),
        );
        let glow = horizon_glow(env.angle).filter(|glow| glow.alpha > 0.0);
        if let Some(glow) = glow {
            self.queue.write_buffer(
                &self.vertices,
                PREVIEW_GLOW_START as u64 * VERTEX_SIZE,
                bytemuck::cast_slice(&glow_vertices(glow.color, glow.alpha, glow.east)),
            );
        }
        let phase = moon_phase(time);
        if self.preview_moon_phase != Some(phase) {
            self.preview_moon_phase = Some(phase);
            self.queue.write_buffer(
                &self.vertices,
                PREVIEW_MOON_START as u64 * VERTEX_SIZE,
                bytemuck::cast_slice(&body_quad(-BODY_DISTANCE, MOON_HALF, moon_rect(phase))),
            );
        }
        let mut draw = PreviewDraw {
            rect,
            draws: [(0, Blend::Add); MAX_LAYERS],
            draw_count: 0,
            has_glow: glow.is_some(),
            has_stars: stars > 0.0 && look.stars,
            show_sun: look.sun,
            show_moon: look.moon,
        };
        let mut layers = [LayerUniform::zeroed(); MAX_LAYERS];
        match look.source {
            SkySource::Builtin(kind) => {
                if self
                    .preview_builtin
                    .as_ref()
                    .is_none_or(|(have, _)| *have != kind)
                {
                    let view = self.builtin_view(kind);
                    let group = Self::preview_group(
                        &self.device,
                        &self.layout,
                        &self.preview_uniform,
                        &self.linear,
                        &view,
                    );
                    self.preview_builtin = Some((kind, group));
                }
                let turn = (seconds / BUILTIN_TURN_SECONDS * look.speed).fract() * TAU;
                layers[0] = layer_uniform(
                    Mat4::from_rotation_y(turn).transpose(),
                    1.0,
                    Blend::Alpha,
                    look.brightness,
                );
                draw.draws[0] = (BUILTIN, Blend::Alpha);
                draw.draw_count = 1;
            }
            SkySource::Pack => {
                for (index, layer) in self.pack.iter().enumerate() {
                    let props = &layer.props;
                    let shown = props.fade.map_or(1.0, |fade| fade.at(time));
                    if shown <= 0.0 {
                        continue;
                    }
                    let rotation = if props.rotate {
                        Mat4::from_axis_angle(
                            Vec3::from(props.axis),
                            TAU * env.angle * props.speed * look.speed,
                        )
                    } else {
                        Mat4::IDENTITY
                    };
                    layers[draw.draw_count] =
                        layer_uniform(rotation.transpose(), shown, props.blend, look.brightness);
                    draw.draws[draw.draw_count] = (index, props.blend);
                    draw.draw_count += 1;
                }
            }
        }
        if draw.draw_count > 0 {
            self.queue.write_buffer(
                &self.layer_uniforms,
                PREVIEW_SLOT as u64 * LAYER_STRIDE,
                bytemuck::cast_slice(&layers[..draw.draw_count]),
            );
        }
        self.preview = Some(draw);
    }

    pub fn draw_preview(&self, pass: &mut wgpu::RenderPass<'_>, (width, height): (u32, u32)) {
        let Some(preview) = &self.preview else {
            return;
        };
        let Some([x, y, w, h]) = clamp_rect(preview.rect, (width, height)) else {
            return;
        };
        let pipelines = &self.pipelines.always;
        pass.set_viewport(x as f32, y as f32, w as f32, h as f32, 0.0, 1.0);
        pass.set_scissor_rect(x, y, w, h);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.set_bind_group(0, &self.preview_sun_group, &[]);
        pass.set_pipeline(&pipelines.plane);
        pass.draw(Self::range(PLANE_START, PLANE_VERTICES), 0..1);
        if preview.has_glow {
            pass.set_pipeline(&pipelines.glow);
            pass.draw(Self::range(PREVIEW_GLOW_START, GLOW_VERTICES), 0..1);
        }
        for (slot, &(index, blend)) in preview.draws[..preview.draw_count].iter().enumerate() {
            let group = if index == BUILTIN {
                self.preview_builtin.as_ref().map(|(_, group)| group)
            } else {
                self.pack.get(index).map(|layer| &layer.preview)
            };
            let Some(group) = group else {
                continue;
            };
            pass.set_pipeline(&pipelines.layers[blend.index()]);
            pass.set_bind_group(0, group, &[]);
            pass.set_bind_group(1, &self.layer_groups[PREVIEW_SLOT + slot], &[]);
            pass.draw(Self::range(PLANE_START, PLANE_VERTICES), 0..1);
        }
        pass.set_bind_group(0, &self.preview_sun_group, &[]);
        if preview.has_stars {
            pass.set_pipeline(&pipelines.stars);
            pass.draw(Self::range(STAR_START, STAR_VERTICES), 0..1);
        }
        if self.has_bodies {
            pass.set_pipeline(&pipelines.body);
            if preview.show_sun {
                pass.draw(Self::range(SUN_START, 6), 0..1);
            }
            if preview.show_moon {
                pass.set_bind_group(0, &self.preview_moon_group, &[]);
                pass.draw(Self::range(PREVIEW_MOON_START, 6), 0..1);
            }
        }
        pass.set_viewport(0.0, 0.0, width as f32, height as f32, 0.0, 1.0);
        pass.set_scissor_rect(0, 0, width, height);
    }

    fn prepare_layers(&mut self, env: &Environment, time: f64, seconds: f32) {
        let dt = self
            .last_seconds
            .map_or(f32::INFINITY, |last| (seconds - last).max(0.0));
        self.last_seconds = Some(seconds);
        self.draw_count = 0;
        self.show_sun = true;
        self.show_moon = true;
        let Some(look) = self.look else {
            return;
        };
        self.show_sun = look.sun;
        self.show_moon = look.moon;
        self.has_stars &= look.stars;
        let clear = 1.0 - env.weather.rain.clamp(0.0, 1.0);
        let mut layers = [LayerUniform::zeroed(); MAX_LAYERS];
        match look.source {
            SkySource::Builtin(_) => {
                if self.builtin.is_some() {
                    let turn = (seconds / BUILTIN_TURN_SECONDS * look.speed).fract() * TAU;
                    layers[0] = layer_uniform(
                        Mat4::from_rotation_y(turn).transpose(),
                        clear,
                        Blend::Alpha,
                        look.brightness,
                    );
                    self.draws[0] = (BUILTIN, Blend::Alpha);
                    self.draw_count = 1;
                }
            }
            SkySource::Pack => {
                for (index, layer) in self.pack.iter().enumerate() {
                    let props = &layer.props;
                    let target = props.fade.map_or(1.0, |fade| fade.at(time)) * clear;
                    let shown =
                        custom_sky::approach(self.shown[index], target, dt, props.transition);
                    self.shown[index] = shown;
                    if shown <= 0.0 {
                        continue;
                    }
                    let rotation = if props.rotate {
                        Mat4::from_axis_angle(
                            Vec3::from(props.axis),
                            TAU * env.angle * props.speed * look.speed,
                        )
                    } else {
                        Mat4::IDENTITY
                    };
                    layers[self.draw_count] =
                        layer_uniform(rotation.transpose(), shown, props.blend, look.brightness);
                    self.draws[self.draw_count] = (index, props.blend);
                    self.draw_count += 1;
                }
            }
        }
        if self.draw_count > 0 {
            self.queue.write_buffer(
                &self.layer_uniforms,
                0,
                bytemuck::cast_slice(&layers[..self.draw_count]),
            );
        }
    }

    pub fn prepare(
        &mut self,
        uniforms: &mut FrameUniforms,
        sky_view_proj: &Mat4,
        env: &Environment,
        time: f64,
        seconds: f32,
    ) {
        self.active = env.dimension == Dimension::Overworld;
        if !self.active {
            return;
        }
        let uniform = sky_uniform(sky_view_proj, env, env.stars);
        uniforms.set(Slot::Sky, bytemuck::bytes_of(&uniform));
        self.has_upper = env.modern_sky;
        self.has_dark = env.modern_sky && env.void_plane && !env.bodies_hidden;
        self.has_stars = env.stars > 0.0;
        let glow = horizon_glow(env.angle).map(|glow| Glow {
            alpha: glow.alpha * env.body_alpha(),
            ..glow
        });
        self.has_glow = glow.is_some_and(|glow| glow.alpha > 0.0);
        if let Some(glow) = glow.filter(|glow| glow.alpha > 0.0) {
            self.queue.write_buffer(
                &self.vertices,
                GLOW_START as u64 * VERTEX_SIZE,
                bytemuck::cast_slice(&glow_vertices(glow.color, glow.alpha, glow.east)),
            );
        }
        self.prepare_layers(env, time, seconds);
        let phase = moon_phase(time);
        if self.has_bodies && self.moon_phase_uploaded != Some(phase) {
            self.moon_phase_uploaded = Some(phase);
            self.queue.write_buffer(
                &self.vertices,
                MOON_START as u64 * VERTEX_SIZE,
                bytemuck::cast_slice(&body_quad(-BODY_DISTANCE, MOON_HALF, moon_rect(phase))),
            );
        }
    }

    fn range(start: usize, count: usize) -> std::ops::Range<u32> {
        start as u32..(start + count) as u32
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_with(|pipelines| &pipelines.always, None, pass);
    }

    pub fn draw_behind(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_with(|pipelines| &pipelines.behind, None, pass);
    }

    fn draw_with(
        &self,
        pick: fn(&DepthPipelines) -> &Pipelines,
        part: Option<SkyPart>,
        pass: &mut wgpu::RenderPass<'_>,
    ) {
        if !self.active {
            return;
        }
        let draws = |which| part.is_none_or(|wanted| wanted == which);
        let pipelines = pick(&self.pipelines);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.set_bind_group(0, &self.sun_group, &[]);
        // Custom skies draw over the dark plane; without one it hides the glow, stars, sun and moon.
        let dark_first = self.draw_count > 0;
        if draws(SkyPart::Base) {
            pass.set_pipeline(&pipelines.plane);
            pass.draw(Self::range(PLANE_START, PLANE_VERTICES), 0..1);
            if self.has_upper {
                pass.set_pipeline(&pipelines.fan);
                pass.draw(Self::range(UPPER_START, FAN_VERTICES), 0..1);
            }
            if self.has_glow {
                pass.set_pipeline(&pipelines.glow);
                pass.draw(Self::range(GLOW_START, GLOW_VERTICES), 0..1);
            }
            if self.has_dark && dark_first {
                pass.set_pipeline(&pipelines.fan);
                pass.draw(Self::range(DARK_START, FAN_VERTICES), 0..1);
            }
        }
        if draws(SkyPart::Layers) && self.draw_count > 0 {
            for (slot, &(index, blend)) in self.draws[..self.draw_count].iter().enumerate() {
                let group = if index == BUILTIN {
                    self.builtin.as_ref().map(|(_, group)| group)
                } else {
                    self.pack.get(index).map(|layer| &layer.group)
                };
                let Some(group) = group else {
                    continue;
                };
                pass.set_pipeline(&pipelines.layers[blend.index()]);
                pass.set_bind_group(0, group, &[]);
                pass.set_bind_group(1, &self.layer_groups[slot], &[]);
                pass.draw(Self::range(PLANE_START, PLANE_VERTICES), 0..1);
            }
            pass.set_bind_group(0, &self.sun_group, &[]);
        }
        if draws(SkyPart::Stars) && self.has_stars {
            pass.set_pipeline(&pipelines.stars);
            pass.draw(Self::range(STAR_START, STAR_VERTICES), 0..1);
        }
        if self.has_bodies && (draws(SkyPart::Sun) || draws(SkyPart::Moon)) {
            pass.set_pipeline(&pipelines.body);
            if draws(SkyPart::Sun) && self.show_sun {
                pass.draw(Self::range(SUN_START, 6), 0..1);
            }
            if draws(SkyPart::Moon) && self.show_moon {
                pass.set_bind_group(0, &self.moon_group, &[]);
                pass.draw(Self::range(MOON_START, 6), 0..1);
            }
        }
        // The 1.21.11 planes belong to the sky itself (and shader packs never run in 1.21.11).
        if self.has_dark && !dark_first && draws(SkyPart::Base) {
            pass.set_bind_group(0, &self.sun_group, &[]);
            pass.set_pipeline(&pipelines.fan);
            pass.draw(Self::range(DARK_START, FAN_VERTICES), 0..1);
        }
    }

    /// Whether there is anything of this part to draw.
    pub(crate) fn shows(&self, part: SkyPart) -> bool {
        self.active
            && match part {
                SkyPart::Base => true,
                SkyPart::Layers => self.draw_count > 0,
                SkyPart::Stars => self.has_stars,
                SkyPart::Sun => self.has_bodies && self.show_sun,
                SkyPart::Moon => self.has_bodies && self.show_moon,
            }
    }

    /// One part of `draw_behind`.
    pub(crate) fn draw_part(&self, part: SkyPart, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_with(|pipelines| &pipelines.behind, Some(part), pass);
    }

    pub(crate) fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    /// The textures of the sun and the moon.
    pub(crate) fn body_views(&self) -> &[wgpu::TextureView; 2] {
        &self.body_views
    }

    pub(crate) fn clear_pack(&mut self) {
        self.pack_planes = None;
    }

    pub(crate) fn prepare_pack(&mut self) {
        self.pack_planes.get_or_insert_with(|| {
            let vertices = pack_plane_vertices();
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("sky planes"),
                size: vertices.len() as u64 * VERTEX_SIZE,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.queue
                .write_buffer(&buffer, 0, bytemuck::cast_slice(&vertices));
            (buffer, vertices.len() as u32)
        });
    }

    /// Sets the sky's own bind group and vertices for a shader pack's pipelines.
    pub(crate) fn bind_pack(&self, pass: &mut wgpu::RenderPass<'_>, group: u32) {
        pass.set_bind_group(group, &self.sun_group, &[]);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
    }

    /// The two sky planes; the caller sets the pipeline. Call before `bind_pack` or call that again after it.
    pub(crate) fn draw_pack_planes(&self, pass: &mut wgpu::RenderPass<'_>) {
        if let Some((buffer, count)) = &self.pack_planes {
            pass.set_vertex_buffer(0, buffer.slice(..));
            pass.draw(0..*count, 0..1);
        }
    }

    pub(crate) fn draw_pack_glow(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.has_glow {
            pass.draw(Self::range(GLOW_START, GLOW_VERTICES), 0..1);
        }
    }

    /// The stars, the sun or the moon; the caller sets the pipeline.
    pub(crate) fn draw_pack_part(&self, part: SkyPart, pass: &mut wgpu::RenderPass<'_>) {
        let range = match part {
            SkyPart::Stars => Self::range(STAR_START, STAR_VERTICES),
            SkyPart::Sun => Self::range(SUN_START, 6),
            SkyPart::Moon => Self::range(MOON_START, 6),
            SkyPart::Base | SkyPart::Layers => return,
        };
        if self.shows(part) {
            pass.draw(range, 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Camera;

    #[test]
    fn without_the_void_plane_the_sky_ends_in_fog() {
        let uniform = |void_plane| {
            let state = SkyState {
                void_plane,
                ..SkyState::default()
            };
            sky_uniform(&Mat4::IDENTITY, &Environment::new(state, Some(12)), 0.0)
        };
        assert_eq!(uniform(false).void_color, uniform(false).fog);
        assert_ne!(uniform(true).void_color, uniform(true).fog);
    }

    #[test]
    fn the_modern_dark_plane_is_a_fan_of_its_own() {
        let state = SkyState {
            modern_sky: true,
            ..SkyState::default()
        };
        let env = Environment::new(state, Some(16));
        let uniform = sky_uniform(&Mat4::IDENTITY, &env, 0.0);
        assert_eq!(uniform.void_color, uniform.fog);
        assert_eq!(env.far, 256.0);
    }

    /// The fan's fog at a pixel of an 854 x 480 frame at FOV 70 and 16 chunks, `None` beside it.
    fn fan_fog(height: f32, pitch: f32, column: f32, row: f32) -> Option<f32> {
        let focal = 240.0 / 35.0_f32.to_radians().tan();
        let (x, y) = ((column + 0.5 - 427.0) / focal, (240.0 - row - 0.5) / focal);
        let (sin, cos) = pitch.to_radians().sin_cos();
        let (up, forward) = (y * cos - sin, cos + y * sin);
        let hit = Vec3::new(x, 0.0, forward) * (height / up);
        if height / up <= 0.0 {
            return None;
        }
        fan_vertices(height, 1.0)
            .chunks(3)
            .find_map(|t| {
                let (b, c) = (Vec3::from(t[1].pos), Vec3::from(t[2].pos));
                let det = b.x * c.z - c.x * b.z;
                let u = (hit.x * c.z - c.x * hit.z) / det;
                let v = (b.x * hit.z - hit.x * b.z) / det;
                (u >= 0.0 && v >= 0.0 && u + v <= 1.0)
                    .then(|| t[0].uv[0] * (1.0 - u - v) + t[1].uv[0] * u + t[2].uv[0] * v)
            })
            .map(|distance| (distance / 256.0).min(1.0))
    }

    /// The blue of real frames `03_y10-down60`, `-down30` and `-level`, whose fog blue is 255.
    #[test]
    fn the_modern_dark_plane_has_the_measured_shades() {
        for (pitch, column, row, blue) in [
            (60.0, 427.0, 4.0, 24.0),
            (60.0, 427.0, 144.0, 20.0),
            (60.0, 30.0, 452.0, 20.0),
            (30.0, 250.0, 116.0, 42.0),
            (30.0, 30.0, 88.0, 69.0),
            (0.0, 30.0, 256.0, 142.0),
            (0.0, 300.0, 256.0, 108.0),
            (0.0, 300.0, 250.0, 161.0),
        ] {
            let ours = fan_fog(DARK_HEIGHT, pitch, column, row).unwrap() * 255.0;
            assert!((ours - blue).abs() < 0.6, "{pitch} {column} {row}: {ours}");
        }
        assert_eq!(fan_fog(DARK_HEIGHT, 0.0, 427.0, 242.0), None);
        assert!(fan_fog(DARK_HEIGHT, 0.0, 427.0, 243.0).is_some());
    }

    /// The red of real frames `03_y10-up20` and `-level`: sky red 120, fog red 184.
    #[test]
    fn the_modern_upper_sky_has_the_measured_shades() {
        for (pitch, column, row, red) in [
            (-20.0, 250.0, 4.0, 128.0),
            (-20.0, 427.0, 60.0, 128.0),
            (-20.0, 30.0, 312.0, 167.0),
            (0.0, 30.0, 4.0, 133.0),
            (0.0, 427.0, 200.0, 158.0),
            (0.0, 30.0, 200.0, 177.0),
        ] {
            let ours = 120.0 + 64.0 * fan_fog(UPPER_HEIGHT, pitch, column, row).unwrap();
            assert!((ours - red).abs() < 0.6, "{pitch} {column} {row}: {ours}");
        }
    }

    #[test]
    fn the_plane_triangle_covers_the_whole_screen() {
        let c: Vec<[f32; 2]> = plane_vertices()
            .iter()
            .map(|v| [v.pos[0], v.pos[1]])
            .collect();
        let [a, b, d] = [c[0], c[1], c[2]];
        let det = (b[1] - d[1]) * (a[0] - d[0]) + (d[0] - b[0]) * (a[1] - d[1]);
        for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
            let l1 = ((b[1] - d[1]) * (x - d[0]) + (d[0] - b[0]) * (y - d[1])) / det;
            let l2 = ((d[1] - a[1]) * (x - d[0]) + (a[0] - d[0]) * (y - d[1])) / det;
            assert!(l1 >= 0.0 && l2 >= 0.0 && 1.0 - l1 - l2 >= 0.0);
        }
    }

    fn shader_ray(rays: &PlaneRays, ndc: [f32; 2]) -> Vec3 {
        let at = |m: &[[f32; 4]; 3]| {
            Vec3::from_slice(&m[0]) * ndc[0]
                + Vec3::from_slice(&m[1]) * ndc[1]
                + Vec3::from_slice(&m[2])
        };
        at(&rays.ray)
    }

    fn old_vertex_ray(inverse: &Mat4, ndc: [f32; 2]) -> Vec3 {
        let unproject = |depth: f32| {
            let h = *inverse * glam::Vec4::new(ndc[0], ndc[1], depth, 1.0);
            h.truncate() / h.w
        };
        unproject(1.0) - unproject(0.0)
    }

    fn screen_error(view_proj: &Mat4, ray: Vec3, ndc: [f32; 2], size: (f64, f64)) -> f64 {
        let clip = view_proj.as_dmat4() * ray.as_dvec3().extend(0.0);
        let (x, y) = (clip.x / clip.w, clip.y / clip.w);
        let scale = |a: f64, b: f32, pixels: f64| ((a - f64::from(b)) * 0.5 * pixels).abs();
        scale(x, ndc[0], size.0).max(scale(y, ndc[1], size.1))
    }

    #[test]
    fn the_plane_ray_stays_within_a_tenth_of_a_pixel_at_4k() {
        let triangle = [[-1.0_f32, -1.0], [3.0, -1.0], [-1.0, 3.0]];
        let size = (3840.0, 2160.0);
        let samples = [-0.97_f32, -0.5, -0.01, 0.0, 0.37, 0.9, 0.99];
        let mut worst_new = 0.0_f64;
        let mut worst_old = 0.0_f64;
        for bob in [
            Mat4::IDENTITY,
            Mat4::from_translation(Vec3::new(0.02, -0.03, 0.0))
                * Mat4::from_rotation_z(0.015)
                * Mat4::from_rotation_x(-0.02),
        ] {
            for step in 0..400 {
                let yaw = -3.1 + step as f32 * 0.0173 + (step % 3) as f32 * 1.0e-4;
                for pitch in [-1.5_f32, -0.8, -0.2, 0.0, 0.1, 0.6, 1.2, 1.5] {
                    let camera = Camera::new(Vec3::ZERO, yaw, pitch);
                    let view_proj = camera.sky_view_proj_with(16.0 / 9.0, 0.1, 4000.0, bob);
                    let rays = plane_rays(&view_proj);
                    let inverse = view_proj.inverse();
                    let old_vertices = triangle.map(|v| old_vertex_ray(&inverse, v));
                    for x in samples {
                        for y in samples {
                            let ndc = [x, y];
                            let det = (triangle[1][1] - triangle[2][1])
                                * (triangle[0][0] - triangle[2][0])
                                + (triangle[2][0] - triangle[1][0])
                                    * (triangle[0][1] - triangle[2][1]);
                            let l0 = ((triangle[1][1] - triangle[2][1]) * (x - triangle[2][0])
                                + (triangle[2][0] - triangle[1][0]) * (y - triangle[2][1]))
                                / det;
                            let l1 = ((triangle[2][1] - triangle[0][1]) * (x - triangle[2][0])
                                + (triangle[0][0] - triangle[2][0]) * (y - triangle[2][1]))
                                / det;
                            let old = old_vertices[0] * l0
                                + old_vertices[1] * l1
                                + old_vertices[2] * (1.0 - l0 - l1);
                            let new_vertices = triangle.map(|v| shader_ray(&rays, v));
                            let new = new_vertices[0] * l0
                                + new_vertices[1] * l1
                                + new_vertices[2] * (1.0 - l0 - l1);
                            worst_new = worst_new.max(screen_error(&view_proj, new, ndc, size));
                            worst_old = worst_old.max(screen_error(&view_proj, old, ndc, size));
                        }
                    }
                }
            }
        }
        assert!(worst_new < 0.1, "new maths is off by {worst_new} px");
        assert!(worst_old > 0.1, "old maths was only off by {worst_old} px");
        eprintln!("worst error: old {worst_old} px, new {worst_new} px");
    }

    #[test]
    fn every_pixel_unprojects_to_a_finite_ray_for_any_camera() {
        let bob = Mat4::from_translation(Vec3::new(0.02, -0.03, 0.0));
        let mut yaw = -3.0_f32;
        while yaw < 3.0 {
            let mut pitch = -1.5_f32;
            while pitch < 1.5 {
                let camera = Camera::new(Vec3::ZERO, yaw, pitch);
                let view_proj = camera.sky_view_proj_with(16.0 / 9.0, 0.1, 4000.0, bob);
                let inverse = view_proj.inverse();
                for (x, y) in [
                    (0.0, 0.0),
                    (-1.0, -1.0),
                    (1.0, 1.0),
                    (1.0, -1.0),
                    (-1.0, 1.0),
                ] {
                    let near = inverse.project_point3(Vec3::new(x, y, 0.0));
                    let far = inverse.project_point3(Vec3::new(x, y, 1.0));
                    assert!(near.is_finite() && far.is_finite());
                    assert!((far - near).length() > 1.0);
                }
                let near = inverse.project_point3(Vec3::new(0.0, 0.0, 0.0));
                let far = inverse.project_point3(Vec3::new(0.0, 0.0, 1.0));
                let ray = (far - near).normalize();
                let forward = bob.inverse().transform_vector3(camera.forward());
                assert!((ray - forward).length() < 1e-3);
                pitch += 0.37;
            }
            yaw += 0.41;
        }
    }

    #[test]
    fn every_measured_star_is_a_square_on_the_sphere() {
        let stars = star_vertices();
        assert_eq!(stars.len(), STARS.len() * 6);
        for (quad, star) in stars.chunks(6).zip(STARS) {
            let center: Vec3 = quad.iter().map(|v| Vec3::from(v.pos)).sum::<Vec3>() / 6.0;
            assert!((center.length() - BODY_DISTANCE).abs() < 1.0);
            let side = (Vec3::from(quad[1].pos) - Vec3::from(quad[0].pos)).length();
            assert!((side - f32::from(star[3]) * 2e-4).abs() < 1e-3, "{side}");
            assert!(quad.iter().all(|v| v.color == [1.0; 4]));
        }
    }

    #[test]
    fn moon_phases_use_the_four_by_two_grid() {
        assert_eq!(moon_rect(0), [0.0, 0.0, 0.25, 0.5]);
        assert_eq!(moon_rect(5), [0.25, 0.5, 0.5, 1.0]);
        assert_eq!(moon_rect(7), [0.75, 0.5, 1.0, 1.0]);
    }

    #[test]
    fn body_quads_span_the_full_texture_rect() {
        let quad = body_quad(BODY_DISTANCE, SUN_HALF, [0.0, 0.0, 1.0, 1.0]);
        let us: Vec<f32> = quad.iter().map(|v| v.uv[0]).collect();
        let vs: Vec<f32> = quad.iter().map(|v| v.uv[1]).collect();
        assert!(us.contains(&0.0) && us.contains(&1.0));
        assert!(vs.contains(&0.0) && vs.contains(&1.0));
    }

    #[test]
    fn the_glow_centre_faces_the_sun_side() {
        let east = glow_vertices([1.0; 3], 0.5, true);
        assert_eq!(east[0].pos, [BODY_DISTANCE, 0.0, 0.0]);
        let west = glow_vertices([1.0; 3], 0.5, false);
        assert_eq!(west[0].pos, [-BODY_DISTANCE, 0.0, 0.0]);
        assert_eq!(east[0].color[3], 0.5);
        assert_eq!(east[1].color[3], 0.0);
    }

    #[test]
    fn the_glow_is_a_flat_fan_that_rises_toward_the_sun() {
        for east in [true, false] {
            let side = if east { 1.0 } else { -1.0 };
            let fan = glow_vertices([1.0; 3], 1.0, east);
            let sun_side = fan
                .iter()
                .skip(1)
                .step_by(3)
                .find(|v| (v.pos[0] * side - GLOW_RADIUS).abs() < 1e-3)
                .unwrap();
            assert!((sun_side.pos[1] - GLOW_BULGE).abs() < 1e-3);
            assert!(sun_side.pos[2].abs() < 1e-3);
            let behind = fan
                .iter()
                .skip(1)
                .step_by(3)
                .find(|v| (v.pos[0] * side + GLOW_RADIUS).abs() < 1e-3)
                .unwrap();
            assert!((behind.pos[1] + GLOW_BULGE).abs() < 1e-3);
            for v in fan.iter().skip(1).step_by(3) {
                let horizontal = (v.pos[0] * v.pos[0] + v.pos[2] * v.pos[2]).sqrt();
                assert!((horizontal - GLOW_RADIUS).abs() < 1e-3);
            }
        }
    }

    #[test]
    fn a_fainter_glow_rises_less() {
        let high = glow_vertices([1.0; 3], 1.0, true);
        let low = glow_vertices([1.0; 3], 0.25, true);
        let top = |fan: &[SkyVertex]| fan.iter().map(|v| v.pos[1]).fold(f32::MIN, f32::max);
        assert!((top(&high) - GLOW_BULGE).abs() < 1e-3);
        assert!((top(&low) - GLOW_BULGE * 0.25).abs() < 1e-3);
    }

    #[test]
    fn texture_sizes_are_checked() {
        let image = |w: u32, h: u32, len: usize| Image {
            width: w,
            height: h,
            rgba: vec![0; len],
        };
        assert!(valid_image(&image(32, 32, 4096), 1, 1));
        assert!(valid_image(&image(128, 64, 128 * 64 * 4), 4, 2));
        assert!(!valid_image(&image(130, 64, 130 * 64 * 4), 4, 2));
        assert!(!valid_image(&image(32, 32, 10), 1, 1));
        assert!(!valid_image(&image(0, 0, 0), 1, 1));
    }

    #[test]
    fn the_preview_faces_the_body_above_the_horizon() {
        for sky in [BuiltinSky::Nebula, BuiltinSky::Sunset, BuiltinSky::Clean] {
            let angle = crate::daylight::celestial_angle(preview_ticks(sky));
            let celestial = Mat4::from_rotation_z(TAU * angle);
            let sun = celestial.transform_vector3(Vec3::Y);
            let body = if sun.y > 0.0 { sun } else { -sun };
            let clip = preview_view_proj(angle, 1.6) * (body * BODY_DISTANCE).extend(1.0);
            assert!(clip.w > 0.0, "{sky:?}");
            let ndc = clip.truncate() / clip.w;
            assert!(ndc.x.abs() < 0.9 && ndc.y.abs() < 0.9, "{sky:?} {ndc}");
        }
        let night = crate::daylight::celestial_angle(preview_ticks(BuiltinSky::Nebula));
        let day = crate::daylight::celestial_angle(preview_ticks(BuiltinSky::Clean));
        assert!(star_brightness(night) > 0.0);
        assert_eq!(star_brightness(day), 0.0);
    }

    #[test]
    fn preview_rects_stay_inside_the_target() {
        assert_eq!(
            clamp_rect([10, 20, 30, 40], (100, 100)),
            Some([10, 20, 30, 40])
        );
        assert_eq!(
            clamp_rect([90, 90, 30, 40], (100, 100)),
            Some([90, 90, 10, 10])
        );
        assert_eq!(clamp_rect([100, 0, 30, 40], (100, 100)), None);
        assert_eq!(clamp_rect([0, 0, 0, 40], (100, 100)), None);
    }
}
