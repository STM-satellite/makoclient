use bytemuck::{Pod, Zeroable};
use glam::{IVec3, Mat4, Vec3};
use mako_assets::Image;

use crate::deferred::Deferred;
use crate::frame_arena::{ArenaSlice, FrameArena};
use crate::frame_uniforms::{FrameUniforms, Slot, VIEW_UNIFORM_SIZE, slot_binding};
use crate::queue_gate::GatedQueue;

pub const SHADOW_RADIUS: f32 = 0.5;
pub const SHADOW_MAX_HEIGHT: f32 = 2.0;
pub const SHADOW_ALPHA: f32 = 0.5;
const SHADOW_LIFT: f32 = 0.01;
const MAX_SHADOW_TEXTURE: u32 = 4096;

const FADE_DISTANCE_SQUARED: f32 = 256.0;
const BABY_SCALE: f32 = 0.5;
const SMALL_DROP_STRENGTH: f32 = 0.75;
const MOB_ARMOR_STAND: u8 = 30;
const MOB_SLIME: u8 = 55;
const MOB_MAGMA_CUBE: u8 = 62;
const OBJECT_ITEM: u8 = 2;

pub fn distance_strength(distance_squared: f32) -> f32 {
    (1.0 - distance_squared / FADE_DISTANCE_SQUARED).clamp(0.0, 1.0)
}

pub fn mob_radius(kind: u8, baby: bool, slime_size: i32) -> f32 {
    let radius = match kind {
        MOB_ARMOR_STAND => return 0.0,
        90 | 91 | 92 | 96 | 94 | 59 => 0.7,
        52 => 1.0,
        93 | 60 | 67 | 101 => 0.3,
        98 => 0.4,
        65 => 0.25,
        100 => 0.75,
        MOB_SLIME | MOB_MAGMA_CUBE => 0.25 * slime_size.clamp(1, 127) as f32,
        _ => SHADOW_RADIUS,
    };
    if baby { radius * BABY_SCALE } else { radius }
}

pub fn object_shadow(kind: u8) -> Option<(f32, f32)> {
    match kind {
        OBJECT_ITEM => Some((0.15, SMALL_DROP_STRENGTH)),
        1 | 10 | 50 | 51 | 70 => Some((SHADOW_RADIUS, 1.0)),
        _ => None,
    }
}

pub const XP_ORB_SHADOW: (f32, f32) = (0.15, SMALL_DROP_STRENGTH);

pub fn shadow_alpha(dy: f32) -> f32 {
    if !(0.0..SHADOW_MAX_HEIGHT).contains(&dy) {
        return 0.0;
    }
    ((1.0 - dy / SHADOW_MAX_HEIGHT) * SHADOW_ALPHA).clamp(0.0, 1.0)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShadowCaster {
    pub position: Vec3,
    pub ground_y: f32,
    pub radius: f32,
    pub strength: f32,
}

#[derive(Debug, Default)]
pub struct Shadows {
    casters: Vec<ShadowCaster>,
    origin: IVec3,
}

impl Shadows {
    /// Sets the integer block the casters pushed here are relative to; zero
    /// means absolute world positions.
    pub fn set_origin(&mut self, origin: IVec3) {
        self.origin = origin;
    }

    pub fn origin(&self) -> IVec3 {
        self.origin
    }

    pub fn clear(&mut self) {
        self.casters.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.casters.is_empty()
    }

    pub fn len(&self) -> usize {
        self.casters.len()
    }

    pub fn push(&mut self, position: Vec3, ground_y: f32, radius: f32, strength: f32) {
        let dy = position.y - ground_y;
        if !position.is_finite()
            || !ground_y.is_finite()
            || radius <= 0.0
            || strength <= 0.0
            || shadow_alpha(dy) <= 0.0
        {
            return;
        }
        self.casters.push(ShadowCaster {
            position,
            ground_y,
            radius,
            strength,
        });
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct ShadowVertex {
    pos: [f32; 3],
    uv: [f32; 2],
    alpha: f32,
}

const VERTEX_SIZE: u64 = std::mem::size_of::<ShadowVertex>() as u64;

fn shadow_vertices(casters: &[ShadowCaster], out: &mut Vec<ShadowVertex>) {
    out.clear();
    for c in casters {
        let y = c.ground_y + SHADOW_LIFT;
        let x0 = c.position.x - c.radius;
        let x1 = c.position.x + c.radius;
        let z0 = c.position.z - c.radius;
        let z1 = c.position.z + c.radius;
        let alpha = shadow_alpha(c.position.y - c.ground_y) * c.strength;
        let corners = [
            ([x0, y, z0], [0.0, 0.0]),
            ([x1, y, z0], [1.0, 0.0]),
            ([x1, y, z1], [1.0, 1.0]),
            ([x0, y, z1], [0.0, 1.0]),
        ];
        for i in [0, 1, 2, 0, 2, 3] {
            out.push(ShadowVertex {
                pos: corners[i].0,
                uv: corners[i].1,
                alpha,
            });
        }
    }
}

pub fn valid_shadow_image(image: &Image) -> bool {
    image.width > 0
        && image.height > 0
        && image.width <= MAX_SHADOW_TEXTURE
        && image.height <= MAX_SHADOW_TEXTURE
        && (image.width as usize)
            .checked_mul(image.height as usize)
            .and_then(|n| n.checked_mul(4))
            == Some(image.rgba.len())
}

pub struct ShadowRenderer {
    device: wgpu::Device,
    queue: GatedQueue,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    pipeline: Deferred<wgpu::RenderPipeline>,
    bind_group: Option<wgpu::BindGroup>,
    vertices: Option<ArenaSlice>,
    vertex_count: u32,
    has_texture: bool,
    scratch: Vec<ShadowVertex>,
}

impl ShadowRenderer {
    pub fn new(
        device: &wgpu::Device,
        queue: &GatedQueue,
        uniforms: &FrameUniforms,
        color_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
    ) -> Self {
        let uniform = uniforms.buffer().clone();
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("entity shadow"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("entity shadow"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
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
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("entity shadow"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = {
            let device = device.clone();
            Deferred::after_first_frame(move || {
                let shader = device.create_shader_module(wgpu::include_wgsl!("shadows.wgsl"));
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("entity shadow"),
                    layout: Some(&pipeline_layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("vs_main"),
                        compilation_options: Default::default(),
                        buffers: &[Some(wgpu::VertexBufferLayout {
                            array_stride: VERTEX_SIZE,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &wgpu::vertex_attr_array![
                                0 => Float32x3, 1 => Float32x2, 2 => Float32
                            ],
                        })],
                    },
                    primitive: Default::default(),
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: depth_format,
                        depth_write_enabled: Some(false),
                        depth_compare: Some(wgpu::CompareFunction::LessEqual),
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    multisample: Default::default(),
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some("fs_main"),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: color_format,
                            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                    }),
                    multiview_mask: None,
                    cache: None,
                })
            })
        };
        Self {
            device: device.clone(),
            queue: queue.clone(),
            layout,
            sampler,
            uniform,
            pipeline,
            bind_group: None,
            vertices: None,
            vertex_count: 0,
            has_texture: false,
            scratch: Vec::new(),
        }
    }

    pub fn set_texture(&mut self, image: &Image) -> bool {
        if !valid_shadow_image(image) {
            return false;
        }
        let extent = wgpu::Extent3d {
            width: image.width,
            height: image.height,
            depth_or_array_layers: 1,
        };
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("entity shadow"),
            size: extent,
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
                rows_per_image: Some(image.height),
            },
            extent,
        );
        let view = texture.create_view(&Default::default());
        self.bind_group = Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("entity shadow"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: slot_binding(&self.uniform, Slot::Shadows, VIEW_UNIFORM_SIZE),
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
        }));
        self.has_texture = true;
        true
    }

    pub fn prepare(
        &mut self,
        uniforms: &mut FrameUniforms,
        arena: &mut FrameArena,
        view_proj: &Mat4,
        shadows: &Shadows,
    ) {
        self.vertices = None;
        self.vertex_count = 0;
        if !self.has_texture || shadows.is_empty() {
            return;
        }
        shadow_vertices(&shadows.casters, &mut self.scratch);
        if self.scratch.is_empty() {
            return;
        }
        self.vertices = arena.upload(bytemuck::cast_slice(&self.scratch));
        if self.vertices.is_some() {
            self.vertex_count = self.scratch.len() as u32;
        }
        let origin = uniforms.offset(shadows.origin());
        uniforms.set_view(Slot::Shadows, view_proj, origin);
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        let (Some(group), Some(vertices)) = (&self.bind_group, &self.vertices) else {
            return;
        };
        if self.vertex_count == 0 {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, group, &[]);
        pass.set_vertex_buffer(0, vertices.slice());
        pass.draw(0..self.vertex_count, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alpha_falls_with_height_and_clamps() {
        assert!((shadow_alpha(0.0) - 0.5).abs() < 1e-6);
        assert!((shadow_alpha(1.0) - 0.25).abs() < 1e-6);
        assert_eq!(shadow_alpha(2.0), 0.0);
        assert_eq!(shadow_alpha(3.0), 0.0);
        assert_eq!(shadow_alpha(-0.5), 0.0);
    }

    #[test]
    fn radii_follow_the_species_and_halve_for_babies() {
        assert_eq!(mob_radius(54, false, 1), 0.5);
        assert_eq!(mob_radius(90, false, 1), 0.7);
        assert_eq!(mob_radius(52, false, 1), 1.0);
        assert_eq!(mob_radius(59, false, 1), 0.7);
        assert_eq!(mob_radius(93, false, 1), 0.3);
        assert_eq!(mob_radius(98, false, 1), 0.4);
        assert_eq!(mob_radius(65, false, 1), 0.25);
        assert_eq!(mob_radius(100, false, 1), 0.75);
        assert_eq!(mob_radius(90, true, 1), 0.35);
        assert_eq!(mob_radius(55, false, 4), 1.0);
        assert_eq!(mob_radius(30, false, 1), 0.0);
        assert_eq!(object_shadow(2), Some((0.15, 0.75)));
        assert_eq!(object_shadow(10), Some((0.5, 1.0)));
        assert_eq!(object_shadow(60), None);
    }

    #[test]
    fn shadows_fade_out_with_the_squared_distance_to_the_camera() {
        assert_eq!(distance_strength(0.0), 1.0);
        assert!((distance_strength(64.0) - 0.75).abs() < 1e-6);
        assert_eq!(distance_strength(256.0), 0.0);
        assert_eq!(distance_strength(900.0), 0.0);
    }

    #[test]
    fn push_filters_invalid_casters() {
        let mut s = Shadows::default();
        assert!(s.is_empty());
        s.push(Vec3::new(0.0, 64.0, 0.0), 64.0, SHADOW_RADIUS, 1.0);
        assert_eq!(s.len(), 1);
        s.push(Vec3::new(0.0, 67.0, 0.0), 64.0, SHADOW_RADIUS, 1.0);
        s.push(Vec3::new(0.0, 64.0, 0.0), 64.0, 0.0, 1.0);
        s.push(Vec3::new(0.0, 64.0, 0.0), 64.0, 0.5, 0.0);
        s.push(Vec3::splat(f32::NAN), 64.0, SHADOW_RADIUS, 1.0);
        assert_eq!(s.len(), 1);
        s.clear();
        assert!(s.is_empty());
    }

    #[test]
    fn quads_sit_on_the_ground_and_span_the_radius() {
        let casters = [ShadowCaster {
            position: Vec3::new(1.0, 65.0, 2.0),
            ground_y: 64.0,
            radius: 0.5,
            strength: 1.0,
        }];
        let mut v = Vec::new();
        shadow_vertices(&casters, &mut v);

        assert_eq!(v.len(), 6);
        assert!(
            v.iter()
                .all(|v| (v.pos[1] - 64.0 - SHADOW_LIFT).abs() < 1e-4)
        );
        let xs: Vec<f32> = v.iter().map(|v| v.pos[0]).collect();
        assert!(xs.iter().any(|&x| (x - 0.5).abs() < 1e-6));
        assert!(xs.iter().any(|&x| (x - 1.5).abs() < 1e-6));
        assert!(v.iter().all(|v| (v.alpha - 0.25).abs() < 1e-6));
    }

    #[test]
    fn texture_sizes_are_checked() {
        assert!(valid_shadow_image(&Image {
            width: 16,
            height: 16,
            rgba: vec![0; 16 * 16 * 4],
        }));
        assert!(!valid_shadow_image(&Image {
            width: 16,
            height: 16,
            rgba: vec![0; 10],
        }));
    }
}
