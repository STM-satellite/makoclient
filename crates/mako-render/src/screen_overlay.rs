use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Quat, Vec3, Vec4};
use mako_assets::Image;

use crate::deferred::Deferred;
use crate::queue_gate::GatedQueue;
use crate::sky::{body_texture, valid_image};

pub const FIRE_ALPHA: f32 = 0.9;
const FIRE_CENTER: Vec3 = Vec3::new(0.3265, -0.2997, -0.4916);
const FIRE_YAW_DEGREES: f32 = 10.0;
const FIRE_HALF: f32 = 0.5;
const QUAD_VERTICES: usize = 6;
const FIRE_VERTICES: usize = 2 * QUAD_VERTICES;
const PUMPKIN_START: usize = FIRE_VERTICES;
const BLOCK_START: usize = PUMPKIN_START + QUAD_VERTICES;
const VIGNETTE_START: usize = BLOCK_START + QUAD_VERTICES;
const PORTAL_START: usize = VIGNETTE_START + QUAD_VERTICES;
const SLEEP_START: usize = PORTAL_START + QUAD_VERTICES;
const FREEZE_START: usize = SLEEP_START + QUAD_VERTICES;
const SPYGLASS_START: usize = FREEZE_START + QUAD_VERTICES;
/// The scope and the four black bars around it.
const NAUSEA_START: usize = SPYGLASS_START + 5 * QUAD_VERTICES;
const MAX_VERTICES: usize = NAUSEA_START + QUAD_VERTICES;
pub const FREEZE_FULL_TICKS: i32 = 140;
const BLOCK_TINT: f32 = 0.1;
const BLOCK_ALPHA: f32 = 0.5;
const BLOCK_DEPTH: f32 = -0.5;
const PORTAL_FLOOR: f32 = 0.2;
const PORTAL_RANGE: f32 = 0.8;
pub const SLEEP_COLOR: [u8; 3] = [0x10, 0x10, 0x20];
pub const SLEEP_MAX_ALPHA: f32 = 220.0 / 255.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FireView {
    pub frame: u64,
    pub drop: f32,
    pub alpha: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PortalView {
    pub frame: u64,
    pub alpha: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct OverlayView {
    pub fire: Option<FireView>,
    pub pumpkin: bool,
    pub block: Option<[f32; 4]>,
    pub vignette: Option<f32>,
    pub portal: Option<PortalView>,
    pub sleep: Option<f32>,
    pub freeze: Option<f32>,
    /// The spyglass scope, with its side as a part of the screen's shorter side.
    pub spyglass: Option<f32>,
    /// The green glow of nausea with Distortion Effects turned down, its strength 0 to 1.
    pub nausea: Option<f32>,
}

/// The scope's side as a part of the screen's shorter side when the spyglass goes up.
pub const SPYGLASS_OPENING: f32 = 0.5;
/// The side it opens to.
pub const SPYGLASS_SCALE: f32 = 1.125;

/// The scope's size one frame on, `ticks` game ticks after the last: half of what is left to
/// the full size per tick, frame by frame, so the first frame already shows a step (real
/// client's frames, `1.21.11-shots-overlay-measure` `spyglass_open`).
pub fn spyglass_opening(scale: f32, ticks: f32) -> f32 {
    scale + (SPYGLASS_SCALE - scale) * (0.5 * ticks).clamp(0.0, 1.0)
}

/// How the world is squeezed and turned at distortion strength `k` (0 to 1), the turning axis
/// being at `angle` degrees: sideways stretched about an axis half way between up and towards
/// the viewer. The stretch grows from nothing with the strength (real client's frames,
/// `1.21.11-shots-overlay-measure` `nausea_full` and `portal_full`).
pub fn view_distortion(k: f32, angle: f32) -> Mat4 {
    if k <= 0.0 {
        return Mat4::IDENTITY;
    }
    let k = k.min(1.0);
    let squeeze = 5.0 / (k * k + 5.0) - 0.04 * k;
    let axis = Vec3::new(0.0, 1.0, 1.0).normalize();
    let turn = Quat::from_axis_angle(axis, angle.to_radians());
    Mat4::from_quat(turn)
        * Mat4::from_scale(Vec3::new(1.0 / (squeeze * squeeze), 1.0, 1.0))
        * Mat4::from_quat(turn.inverse())
}

/// The scope in the middle, then black above, below, left and right of it.
fn spyglass_quads(aspect: f32, scale: f32) -> [[Vertex; QUAD_VERTICES]; 5] {
    let (x, y) = if aspect >= 1.0 {
        (scale / aspect, scale)
    } else {
        (scale, scale * aspect)
    };
    let rect = |x0: f32, y0: f32, x1: f32, y1: f32| {
        let corner = |x: f32, y: f32| Vec4::new(x, y, 0.0, 1.0);
        quad(
            [
                corner(x0, y0),
                corner(x1, y0),
                corner(x1, y1),
                corner(x0, y1),
            ],
            [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
            1.0,
            1.0,
        )
    };
    let (x_in, y_in) = (x.min(1.0), y.min(1.0));
    [
        rect(-x, -y, x, y),
        rect(-1.0, y_in, 1.0, 1.0),
        rect(-1.0, -1.0, 1.0, -y_in),
        rect(-1.0, -y_in, -x_in, y_in),
        rect(x_in, -y_in, 1.0, y_in),
    ]
}

pub fn sleep_alpha(ticks: f32) -> f32 {
    let fraction = if ticks <= 100.0 {
        ticks / 100.0
    } else {
        1.0 - (ticks - 100.0) / 10.0
    };
    fraction.clamp(0.0, 1.0) * SLEEP_MAX_ALPHA
}

pub fn freeze_alpha(ticks: i32) -> f32 {
    ticks.clamp(0, FREEZE_FULL_TICKS) as f32 / FREEZE_FULL_TICKS as f32
}

pub fn portal_alpha(progress: f32) -> f32 {
    if progress < 1.0 {
        let square = progress * progress;
        square * square * PORTAL_RANGE + PORTAL_FLOOR
    } else {
        progress
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
struct Vertex {
    clip: [f32; 4],
    uv: [f32; 2],
    alpha: f32,
    tint: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layer {
    Block,
    Fire,
    Vignette,
    Pumpkin,
    Spyglass,
    Portal,
    Nausea,
    Sleep,
    Freeze,
}

const LAYERS: [Layer; 9] = [
    Layer::Block,
    Layer::Fire,
    Layer::Vignette,
    Layer::Pumpkin,
    Layer::Spyglass,
    Layer::Freeze,
    Layer::Portal,
    Layer::Nausea,
    Layer::Sleep,
];

fn quad(corners: [Vec4; 4], uv: [[f32; 2]; 4], alpha: f32, tint: f32) -> [Vertex; QUAD_VERTICES] {
    [0, 1, 2, 0, 2, 3].map(|i: usize| Vertex {
        clip: corners[i].to_array(),
        uv: uv[i],
        alpha,
        tint,
    })
}

fn fire_quads(projection: &Mat4, view: FireView, frames: u64) -> [[Vertex; QUAD_VERTICES]; 2] {
    let frame = (view.frame % frames.max(1)) as f32;
    let (top, bottom) = (
        frame / frames.max(1) as f32,
        (frame + 1.0) / frames.max(1) as f32,
    );
    [-1.0f32, 1.0].map(|side| {
        let center = Vec3::new(
            side * FIRE_CENTER.x,
            FIRE_CENTER.y - view.drop,
            FIRE_CENTER.z,
        );
        let (sin, cos) = (side * FIRE_YAW_DEGREES).to_radians().sin_cos();
        let across = Vec3::new(cos, 0.0, sin) * FIRE_HALF;
        let up = Vec3::Y * FIRE_HALF;
        let corner = |v: Vec3| *projection * (center + v).extend(1.0);
        quad(
            [
                corner(-across - up),
                corner(across - up),
                corner(across + up),
                corner(up - across),
            ],
            [[1.0, bottom], [0.0, bottom], [0.0, top], [1.0, top]],
            view.alpha,
            1.0,
        )
    })
}

fn block_quad(projection: &Mat4, rect: [f32; 4]) -> [Vertex; QUAD_VERTICES] {
    let [u0, v0, u1, v1] = rect;
    let corner = |x: f32, y: f32| *projection * Vec4::new(x, y, BLOCK_DEPTH, 1.0);
    quad(
        [
            corner(-1.0, -1.0),
            corner(1.0, -1.0),
            corner(1.0, 1.0),
            corner(-1.0, 1.0),
        ],
        [[u1, v1], [u0, v1], [u0, v0], [u1, v0]],
        BLOCK_ALPHA,
        BLOCK_TINT,
    )
}

fn full_screen(alpha: f32, tint: f32, rows: (f32, f32)) -> [Vertex; QUAD_VERTICES] {
    let corner = |x: f32, y: f32| Vec4::new(x, y, 0.0, 1.0);
    quad(
        [
            corner(-1.0, -1.0),
            corner(1.0, -1.0),
            corner(1.0, 1.0),
            corner(-1.0, 1.0),
        ],
        [[0.0, rows.1], [1.0, rows.1], [1.0, rows.0], [0.0, rows.0]],
        alpha,
        tint,
    )
}

struct Pipelines {
    blend: wgpu::RenderPipeline,
    shade: wgpu::RenderPipeline,
    glow: wgpu::RenderPipeline,
}

pub struct ScreenOverlay {
    layout: wgpu::BindGroupLayout,
    nearest: wgpu::Sampler,
    linear: wgpu::Sampler,
    pipelines: Deferred<Pipelines>,
    vertices: wgpu::Buffer,
    fire: Option<(wgpu::BindGroup, u64)>,
    pumpkin: Option<wgpu::BindGroup>,
    portal: Option<(wgpu::BindGroup, u64)>,
    vignette: Option<wgpu::BindGroup>,
    sleep: Option<wgpu::BindGroup>,
    freeze: Option<wgpu::BindGroup>,
    spyglass: Option<wgpu::BindGroup>,
    black: Option<wgpu::BindGroup>,
    nausea: Option<wgpu::BindGroup>,
    atlas: Option<wgpu::BindGroup>,
    view: OverlayView,
}

impl ScreenOverlay {
    pub fn new(
        device: &wgpu::Device,
        color_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
    ) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("screen overlay"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("screen overlay"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipelines = {
            let device = device.clone();
            Deferred::after_first_frame(move || {
                let shader =
                    device.create_shader_module(wgpu::include_wgsl!("screen_overlay.wgsl"));
                let pipeline =
                    |label: &'static str, fragment: &'static str, blend: wgpu::BlendState| {
                        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                            label: Some(label),
                            layout: Some(&pipeline_layout),
                            vertex: wgpu::VertexState {
                                module: &shader,
                                entry_point: Some("vs_main"),
                                compilation_options: Default::default(),
                                buffers: &[Some(wgpu::VertexBufferLayout {
                                    array_stride: std::mem::size_of::<Vertex>() as u64,
                                    step_mode: wgpu::VertexStepMode::Vertex,
                                    attributes: &wgpu::vertex_attr_array![
                                        0 => Float32x4,
                                        1 => Float32x2,
                                        2 => Float32,
                                        3 => Float32,
                                    ],
                                })],
                            },
                            primitive: Default::default(),
                            depth_stencil: Some(wgpu::DepthStencilState {
                                format: depth_format,
                                depth_write_enabled: Some(false),
                                depth_compare: Some(wgpu::CompareFunction::Always),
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
                                    blend: Some(blend),
                                    write_mask: wgpu::ColorWrites::COLOR,
                                })],
                            }),
                            multiview_mask: None,
                            cache: None,
                        })
                    };
                let blend = pipeline(
                    "screen overlay",
                    "fs_main",
                    wgpu::BlendState::ALPHA_BLENDING,
                );
                let shade = pipeline(
                    "screen overlay vignette",
                    "fs_vignette",
                    wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::Zero,
                            dst_factor: wgpu::BlendFactor::OneMinusSrc,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::Zero,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                    },
                );
                let add = wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                };
                let glow = pipeline(
                    "screen overlay nausea",
                    "fs_nausea",
                    wgpu::BlendState {
                        color: add,
                        alpha: add,
                    },
                );
                Pipelines { blend, shade, glow }
            })
        };
        let sampler = |filter: wgpu::FilterMode| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("screen overlay"),
                mag_filter: filter,
                min_filter: filter,
                ..Default::default()
            })
        };
        Self {
            pipelines,
            nearest: sampler(wgpu::FilterMode::Nearest),
            linear: sampler(wgpu::FilterMode::Linear),
            vertices: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("screen overlay"),
                size: (MAX_VERTICES * std::mem::size_of::<Vertex>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            layout,
            fire: None,
            pumpkin: None,
            portal: None,
            vignette: None,
            sleep: None,
            freeze: None,
            spyglass: None,
            black: None,
            nausea: None,
            atlas: None,
            view: OverlayView::default(),
        }
    }

    fn bind(
        &self,
        device: &wgpu::Device,
        texture: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("screen overlay"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(texture),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        })
    }

    fn group(
        &self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        image: &Image,
        sampler: &wgpu::Sampler,
    ) -> wgpu::BindGroup {
        let texture = body_texture(device, queue, "screen overlay", image);
        self.bind(device, &texture, sampler)
    }

    fn strip_frames(image: Option<&Image>) -> Option<(&Image, u64)> {
        let image = image
            .filter(|image| valid_image(image, 1, 1) && image.height.is_multiple_of(image.width))?;
        Some((image, u64::from(image.height / image.width)))
    }

    pub fn set_textures(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        images: &[Option<Image>; 4],
    ) {
        let [fire, pumpkin, portal, vignette] = images;
        if self.sleep.is_none() {
            let [r, g, b] = SLEEP_COLOR;
            let dark = Image {
                width: 1,
                height: 1,
                rgba: vec![r, g, b, 255],
            };
            self.sleep = Some(self.group(device, queue, &dark, &self.nearest));
        }
        if let Some((fire, frames)) = Self::strip_frames(fire.as_ref()) {
            self.fire = Some((self.group(device, queue, fire, &self.nearest), frames));
        }
        if let Some((portal, frames)) = Self::strip_frames(portal.as_ref()) {
            self.portal = Some((self.group(device, queue, portal, &self.nearest), frames));
        }
        if let Some(pumpkin) = pumpkin.as_ref().filter(|image| valid_image(image, 1, 1)) {
            self.pumpkin = Some(self.group(device, queue, pumpkin, &self.linear));
        }
        if let Some(vignette) = vignette.as_ref().filter(|image| valid_image(image, 1, 1)) {
            self.vignette = Some(self.group(device, queue, vignette, &self.linear));
        }
    }

    pub fn set_freeze_texture(&mut self, device: &wgpu::Device, queue: &GatedQueue, image: &Image) {
        if valid_image(image, 1, 1) {
            // The texture ships without blur metadata, so it is sampled texel by texel.
            self.freeze = Some(self.group(device, queue, image, &self.nearest));
        }
    }

    /// The texture of what the player wears over their eyes (a carved pumpkin, or any item
    /// with a camera overlay) and whether its metadata asks for blur, `None` to drop it.
    pub fn set_camera_overlay(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        image: Option<(&Image, bool)>,
    ) {
        self.pumpkin = image
            .filter(|(image, _)| valid_image(image, 1, 1))
            .map(|(image, blur)| {
                let sampler = if blur { &self.linear } else { &self.nearest };
                self.group(device, queue, image, sampler)
            });
    }

    pub fn set_spyglass_texture(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        image: &Image,
    ) {
        if !valid_image(image, 1, 1) {
            return;
        }
        let black = Image {
            width: 1,
            height: 1,
            rgba: vec![0, 0, 0, 255],
        };
        self.black = Some(self.group(device, queue, &black, &self.nearest));
        self.spyglass = Some(self.group(device, queue, image, &self.nearest));
    }

    pub fn set_nausea_texture(&mut self, device: &wgpu::Device, queue: &GatedQueue, image: &Image) {
        if valid_image(image, 1, 1) {
            self.nausea = Some(self.group(device, queue, image, &self.linear));
        }
    }

    pub fn set_atlas(&mut self, device: &wgpu::Device, atlas: &wgpu::TextureView) {
        self.atlas = Some(self.bind(device, atlas, &self.nearest));
    }

    pub fn set_view(&mut self, view: OverlayView) {
        self.view = view;
    }

    fn shows(&self, layer: Layer) -> bool {
        match layer {
            Layer::Block => self.atlas.is_some() && self.view.block.is_some(),
            Layer::Fire => self.fire.is_some() && self.view.fire.is_some(),
            Layer::Vignette => self.vignette.is_some() && self.view.vignette.is_some(),
            Layer::Pumpkin => {
                self.pumpkin.is_some() && self.view.pumpkin && !self.shows(Layer::Spyglass)
            }
            Layer::Spyglass => self.spyglass.is_some() && self.view.spyglass.is_some(),
            Layer::Nausea => self.nausea.is_some() && self.view.nausea.is_some(),
            Layer::Portal => self.portal.is_some() && self.view.portal.is_some(),
            Layer::Sleep => self.sleep.is_some() && self.view.sleep.is_some(),
            Layer::Freeze => self.freeze.is_some() && self.view.freeze.is_some(),
        }
    }

    pub fn is_active(&self) -> bool {
        LAYERS.into_iter().any(|layer| self.shows(layer))
    }

    pub fn prepare(&self, queue: &GatedQueue, projection: &Mat4) {
        if !self.is_active() {
            return;
        }
        let mut vertices = [Vertex::zeroed(); MAX_VERTICES];
        if let (Some((_, frames)), Some(view)) = (&self.fire, self.view.fire) {
            let quads = fire_quads(projection, view, *frames);
            vertices[..QUAD_VERTICES].copy_from_slice(&quads[0]);
            vertices[QUAD_VERTICES..FIRE_VERTICES].copy_from_slice(&quads[1]);
        }
        vertices[PUMPKIN_START..BLOCK_START].copy_from_slice(&full_screen(1.0, 1.0, (0.0, 1.0)));
        if let Some(rect) = self.view.block {
            vertices[BLOCK_START..VIGNETTE_START].copy_from_slice(&block_quad(projection, rect));
        }
        if let Some(brightness) = self.view.vignette {
            vertices[VIGNETTE_START..PORTAL_START].copy_from_slice(&full_screen(
                1.0,
                brightness,
                (0.0, 1.0),
            ));
        }
        if let (Some((_, frames)), Some(view)) = (&self.portal, self.view.portal) {
            let rows = portal_rows(view.frame, *frames);
            vertices[PORTAL_START..SLEEP_START]
                .copy_from_slice(&full_screen(view.alpha, 1.0, rows));
        }
        if let Some(alpha) = self.view.sleep {
            vertices[SLEEP_START..FREEZE_START].copy_from_slice(&full_screen(
                alpha,
                1.0,
                (0.0, 1.0),
            ));
        }
        if let Some(alpha) = self.view.freeze {
            vertices[FREEZE_START..SPYGLASS_START].copy_from_slice(&full_screen(
                alpha,
                1.0,
                (0.0, 1.0),
            ));
        }
        if let Some(scale) = self.view.spyglass {
            let aspect = projection.y_axis.y / projection.x_axis.x;
            let quads = spyglass_quads(aspect, scale);
            vertices[SPYGLASS_START..NAUSEA_START].copy_from_slice(quads.as_flattened());
        }
        if let Some(strength) = self.view.nausea {
            vertices[NAUSEA_START..].copy_from_slice(&nausea_quad(strength));
        }
        queue.write_buffer(&self.vertices, 0, bytemuck::cast_slice(&vertices));
    }

    fn layer(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipeline: &wgpu::RenderPipeline,
        group: &wgpu::BindGroup,
        vertices: std::ops::Range<usize>,
    ) {
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, group, &[]);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.draw(vertices.start as u32..vertices.end as u32, 0..1);
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if let Some(group) = self.atlas.as_ref().filter(|_| self.shows(Layer::Block)) {
            self.layer(
                pass,
                &self.pipelines.blend,
                group,
                BLOCK_START..VIGNETTE_START,
            );
        }
        if let Some((group, _)) = self.fire.as_ref().filter(|_| self.shows(Layer::Fire)) {
            self.layer(pass, &self.pipelines.blend, group, 0..FIRE_VERTICES);
        }
        if let Some(group) = self
            .vignette
            .as_ref()
            .filter(|_| self.shows(Layer::Vignette))
        {
            self.layer(
                pass,
                &self.pipelines.shade,
                group,
                VIGNETTE_START..PORTAL_START,
            );
        }
        if let Some(group) = self.pumpkin.as_ref().filter(|_| self.shows(Layer::Pumpkin)) {
            self.layer(
                pass,
                &self.pipelines.blend,
                group,
                PUMPKIN_START..BLOCK_START,
            );
        }
        if let Some((scope, black)) = self.spyglass.as_ref().zip(self.black.as_ref())
            && self.shows(Layer::Spyglass)
        {
            let bars = SPYGLASS_START + QUAD_VERTICES;
            self.layer(pass, &self.pipelines.blend, scope, SPYGLASS_START..bars);
            self.layer(pass, &self.pipelines.blend, black, bars..NAUSEA_START);
        }
        if let Some(group) = self.freeze.as_ref().filter(|_| self.shows(Layer::Freeze)) {
            self.layer(
                pass,
                &self.pipelines.blend,
                group,
                FREEZE_START..SPYGLASS_START,
            );
        }
        if let Some((group, _)) = self.portal.as_ref().filter(|_| self.shows(Layer::Portal)) {
            self.layer(
                pass,
                &self.pipelines.blend,
                group,
                PORTAL_START..SLEEP_START,
            );
        }
        if let Some(group) = self.nausea.as_ref().filter(|_| self.shows(Layer::Nausea)) {
            self.layer(
                pass,
                &self.pipelines.glow,
                group,
                NAUSEA_START..MAX_VERTICES,
            );
        }
        if let Some(group) = self.sleep.as_ref().filter(|_| self.shows(Layer::Sleep)) {
            self.layer(
                pass,
                &self.pipelines.blend,
                group,
                SLEEP_START..FREEZE_START,
            );
        }
    }
}

/// The nausea picture over the screen at strength `q`: a square `2 - q` times the screen's
/// size about its middle, added with a tint that grows with `q` (Minecraft Wiki, Nausea; real
/// client's frames, `1.21.11-shots-overlay-measure` `nausea_off`).
fn nausea_quad(strength: f32) -> [Vertex; QUAD_VERTICES] {
    let strength = strength.clamp(0.0, 1.0);
    let size = 2.0 - strength;
    let corner = |x: f32, y: f32| Vec4::new(x * size, y * size, 0.0, 1.0);
    quad(
        [
            corner(-1.0, -1.0),
            corner(1.0, -1.0),
            corner(1.0, 1.0),
            corner(-1.0, 1.0),
        ],
        [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
        strength,
        1.0,
    )
}

fn portal_rows(frame: u64, frames: u64) -> (f32, f32) {
    let frames = frames.max(1);
    let index = frame % frames;
    (
        index as f32 / frames as f32,
        (index + 1) as f32 / frames as f32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::first_person::hand_projection_fov;

    #[test]
    fn the_overlay_shader_validates() {
        use wgpu::naga::valid::{Capabilities, ValidationFlags, Validator};
        let module =
            wgpu::naga::front::wgsl::parse_str(include_str!("screen_overlay.wgsl")).unwrap();
        Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&module)
            .unwrap();
    }

    #[test]
    fn fire_texel_edges_land_where_the_real_client_draws_them() {
        let projection = hand_projection_fov(1280.0 / 720.0, 70.0);
        let view = FireView {
            frame: 0,
            drop: 0.0,
            alpha: FIRE_ALPHA,
        };
        let quads = fire_quads(&projection, view, 32);
        let right = &quads[1];
        let (left_edge, right_edge) = (right[0].clip, right[1].clip);
        let screen_x = |texel: f32| {
            let t = texel / 16.0;
            let x = left_edge[0] + (right_edge[0] - left_edge[0]) * t;
            let w = left_edge[3] + (right_edge[3] - left_edge[3]) * t;
            640.0 + 640.0 * x / w
        };
        let measured = [717.0, 779.0, 844.0, 911.0, 981.0, 1055.0, 1132.0];
        for (i, want) in measured.into_iter().enumerate() {
            let got = screen_x(4.0 + i as f32);
            assert!((got - want).abs() < 1.0, "texel {i}: {got} {want}");
        }
        for (l, r) in quads[0].iter().zip(&quads[1]) {
            assert!((l.clip[1] - r.clip[1]).abs() < 0.2);
        }
    }

    #[test]
    fn fire_frames_wrap_and_low_fire_only_moves_down() {
        let projection = Mat4::IDENTITY;
        let at = |frame, drop| {
            fire_quads(
                &projection,
                FireView {
                    frame,
                    drop,
                    alpha: 0.5,
                },
                32,
            )
        };
        assert_eq!(at(33, 0.0), at(1, 0.0));
        let (normal, low) = (at(0, 0.0), at(0, 0.25));
        for (a, b) in normal.iter().flatten().zip(low.iter().flatten()) {
            assert_eq!((a.clip[0], a.uv, a.alpha), (b.clip[0], b.uv, 0.5));
            assert!((a.clip[1] - b.clip[1] - 0.25).abs() < 1e-6);
        }
    }

    #[test]
    fn the_spyglass_scope_opens_from_half_to_nine_eighths() {
        let mut scale = spyglass_opening(SPYGLASS_OPENING, 1.0);
        assert!((scale - 0.8125).abs() < 1e-6);
        scale = spyglass_opening(scale, 1.0);
        assert!((scale - 0.96875).abs() < 1e-6);
        // A long frame stops at the full size.
        assert_eq!(spyglass_opening(scale, 40.0), SPYGLASS_SCALE);
        // At full size on a 854x480 screen the scope is wider than high and the bars cover
        // only the sides.
        let [scope, above, _, left, _] = spyglass_quads(854.0 / 480.0, SPYGLASS_SCALE);
        assert!((scope[1].clip[0] - 1.125 * 480.0 / 854.0).abs() < 1e-6);
        assert_eq!(left[1].clip[0], -scope[1].clip[0]);
        assert_eq!(above[0].clip[1], 1.0);
    }

    #[test]
    fn the_nausea_picture_shrinks_onto_the_screen_as_it_grows_stronger() {
        assert_eq!(nausea_quad(1.0)[2].clip, [1.0, 1.0, 0.0, 1.0]);
        let faint = nausea_quad(0.4);
        assert!((faint[2].clip[0] - 1.6).abs() < 1e-6);
        assert_eq!(faint[2].alpha, 0.4);
    }

    #[test]
    fn the_sleep_overlay_fades_in_over_five_seconds_and_out_over_half_a_second() {
        assert_eq!(sleep_alpha(0.0), 0.0);
        assert!((sleep_alpha(50.0) - 110.0 / 255.0).abs() < 1e-6);
        assert!((sleep_alpha(100.0) - 220.0 / 255.0).abs() < 1e-6);
        assert!((sleep_alpha(105.0) - 110.0 / 255.0).abs() < 1e-6);
        assert_eq!(sleep_alpha(110.0), 0.0);
        assert_eq!(sleep_alpha(200.0), 0.0);
    }

    #[test]
    fn the_freeze_overlay_follows_the_frozen_ticks_up_to_the_maximum() {
        assert_eq!(freeze_alpha(0), 0.0);
        assert_eq!(freeze_alpha(-5), 0.0);
        assert_eq!(freeze_alpha(70), 0.5);
        assert_eq!(freeze_alpha(140), 1.0);
        assert_eq!(freeze_alpha(300), 1.0);
    }

    #[test]
    fn the_portal_overlay_starts_faint_and_reaches_full_strength() {
        assert!((portal_alpha(0.0) - 0.2).abs() < 1e-6);
        assert!((portal_alpha(0.5) - (0.0625 * 0.8 + 0.2)).abs() < 1e-6);
        assert!((portal_alpha(0.999) - 1.0).abs() < 0.01);
        assert_eq!(portal_alpha(1.0), 1.0);
        let mut last = 0.0;
        for i in 0..=100 {
            let alpha = portal_alpha(i as f32 / 100.0);
            assert!(alpha >= last);
            last = alpha;
        }
    }

    #[test]
    fn the_block_overlay_is_dark_half_transparent_and_zoomed_into_the_tile() {
        let projection = hand_projection_fov(16.0 / 9.0, 70.0);
        let quad = block_quad(&projection, [0.25, 0.5, 0.3125, 0.5625]);
        assert!(quad.iter().all(|v| v.alpha == 0.5 && v.tint == 0.1));
        assert!(
            quad.iter().all(|v| {
                (0.25..=0.3125).contains(&v.uv[0]) && (0.5..=0.5625).contains(&v.uv[1])
            })
        );
        assert!(quad.iter().all(|v| (v.clip[0] / v.clip[3]).abs() > 1.0));
        assert!(quad.iter().all(|v| (v.clip[1] / v.clip[3]).abs() > 1.0));
    }

    #[test]
    fn full_screen_layers_carry_their_strength_and_frame_rows() {
        let quad = full_screen(0.6, 0.3, (0.25, 0.5));
        assert!(quad.iter().all(|v| v.alpha == 0.6 && v.tint == 0.3));
        assert!(quad.iter().all(|v| v.uv[1] == 0.25 || v.uv[1] == 0.5));
    }

    #[test]
    fn portal_frames_wrap_over_the_strip() {
        assert_eq!(portal_rows(0, 32), (0.0, 1.0 / 32.0));
        assert_eq!(portal_rows(33, 32), portal_rows(1, 32));
        assert_eq!(portal_rows(5, 0), (0.0, 1.0));
    }
}
