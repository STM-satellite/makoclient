use bytemuck::{Pod, Zeroable};
use mako_assets::Image;

use crate::deferred::Deferred;
use crate::queue_gate::GatedQueue;
use crate::sky::{body_texture, valid_image};

/// The 1.8.9 overlay strength.
pub const OVERLAY_ALPHA: f32 = 0.5;
/// The 1.21 overlay strength, measured from real frames.
pub const MODERN_OVERLAY_ALPHA: f32 = 0.1;
const SCROLL_DEGREES: f32 = 64.0;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct OverlayUniform {
    params: [f32; 4],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaterView {
    pub brightness: f32,
    pub yaw_degrees: f32,
    pub pitch_degrees: f32,
    pub alpha: f32,
}

pub fn overlay_params(view: WaterView) -> [f32; 4] {
    [
        view.brightness.clamp(0.0, 1.0),
        -view.yaw_degrees / SCROLL_DEGREES,
        view.pitch_degrees / SCROLL_DEGREES,
        view.alpha,
    ]
}

pub struct WaterOverlay {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    pipeline: Deferred<wgpu::RenderPipeline>,
    group: Option<wgpu::BindGroup>,
    view: Option<WaterView>,
}

impl WaterOverlay {
    pub fn new(
        device: &wgpu::Device,
        color_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
    ) -> Self {
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("water overlay"),
            size: std::mem::size_of::<OverlayUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("water overlay"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("water overlay"),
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
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("water overlay"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = {
            let device = device.clone();
            Deferred::after_first_frame(move || {
                let shader = device.create_shader_module(wgpu::include_wgsl!("water_overlay.wgsl"));
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("water overlay"),
                    layout: Some(&pipeline_layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("vs_main"),
                        compilation_options: Default::default(),
                        buffers: &[],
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
            layout,
            sampler,
            uniform,
            pipeline,
            group: None,
            view: None,
        }
    }

    pub fn set_texture(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        image: &Image,
    ) -> bool {
        if !valid_image(image, 1, 1) {
            return false;
        }
        let texture = body_texture(device, queue, "water overlay", image);
        self.group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("water overlay"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&texture),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        }));
        true
    }

    pub fn set_view(&mut self, view: Option<WaterView>) {
        self.view = view;
    }

    pub fn is_active(&self) -> bool {
        self.view.is_some() && self.group.is_some()
    }

    pub fn prepare(&self, queue: &GatedQueue) {
        if let Some(view) = self.view.filter(|_| self.group.is_some()) {
            let uniform = OverlayUniform {
                params: overlay_params(view),
            };
            queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        }
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        let (Some(group), Some(_)) = (&self.group, self.view) else {
            return;
        };
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, group, &[]);
        pass.draw(0..6, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_tile_and_particle_shaders_validate() {
        use wgpu::naga::valid::{Capabilities, ValidationFlags, Validator};
        for source in [
            include_str!("water_overlay.wgsl"),
            include_str!("tiles.wgsl"),
            include_str!("particles.wgsl"),
        ] {
            let module = wgpu::naga::front::wgsl::parse_str(source).unwrap();
            Validator::new(ValidationFlags::all(), Capabilities::all())
                .validate(&module)
                .unwrap();
        }
    }

    #[test]
    fn the_overlay_scrolls_with_the_view_and_is_half_transparent() {
        let params = overlay_params(WaterView {
            brightness: 2.0,
            yaw_degrees: 64.0,
            pitch_degrees: -32.0,
            alpha: OVERLAY_ALPHA,
        });
        assert_eq!(params, [1.0, -1.0, -0.5, 0.5]);
    }
}
