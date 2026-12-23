use crate::deferred::Deferred;
use crate::queue_gate::GatedQueue;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlurLook {
    pub radius: f32,
    pub saturation: f32,
    pub brightness: f32,
    /// A Gaussian with a tap every two screen pixels instead of the five tap kernel of the
    /// older looks, which streaks sharp detail (the HUD under the 1.21.11 menus).
    pub smooth: bool,
}

impl Default for BlurLook {
    fn default() -> Self {
        Self {
            radius: 1.0,
            saturation: 0.45,
            brightness: 0.72,
            smooth: false,
        }
    }
}

impl BlurLook {
    pub const MODS_MENU: Self = Self {
        radius: 4.0,
        saturation: 0.3,
        brightness: 0.5,
        smooth: false,
    };
    /// The 1.21.11 menu background: Menu Background Blurriness 5; the darkening is drawn on top by
    /// the menu.
    pub const MENU: Self = Self {
        radius: 4.0,
        saturation: 1.0,
        brightness: 1.0,
        smooth: true,
    };
    /// Twice [`Self::MENU`]'s, for Menu Background Blurriness 10.
    pub const MAX_RADIUS: f32 = 8.0;
    pub const MAX_SATURATION: f32 = 2.0;

    /// The menu background at this Menu Background Blurriness (0 to 10); none at 0.
    pub fn menu(blurriness: i32) -> Option<Self> {
        (blurriness > 0).then(|| Self {
            radius: Self::MENU.radius * blurriness.min(10) as f32 / 5.0,
            ..Self::MENU
        })
    }

    pub fn clamped(self) -> Self {
        let clamp = |value: f32, fallback: f32, max: f32| {
            if value.is_finite() {
                value.clamp(0.0, max)
            } else {
                fallback
            }
        };
        let base = Self::default();
        Self {
            radius: clamp(self.radius, base.radius, Self::MAX_RADIUS),
            saturation: clamp(self.saturation, base.saturation, Self::MAX_SATURATION),
            brightness: clamp(self.brightness, base.brightness, 1.0),
            smooth: self.smooth,
        }
    }

    fn uniform(self) -> [f32; 4] {
        [
            self.radius,
            self.saturation,
            self.brightness,
            if self.smooth { 1.0 } else { 0.0 },
        ]
    }
}

/// The part of the blur that does not depend on the window size.
pub(crate) struct BlurPipelines {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    horizontal: wgpu::RenderPipeline,
    vertical: wgpu::RenderPipeline,
    copy: wgpu::RenderPipeline,
}

impl BlurPipelines {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat, plain: bool) -> Self {
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("menu blur"),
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
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let shader = device.create_shader_module(wgpu::include_wgsl!("blur.wgsl"));
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("menu blur"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |fragment| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("menu blur"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("fullscreen"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fragment),
                    compilation_options: Default::default(),
                    targets: &[Some(format.into())],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        Self {
            horizontal: pipeline("horizontal"),
            vertical: pipeline(if plain { "vertical_plain" } else { "vertical" }),
            copy: pipeline("copy"),
            layout,
            sampler,
        }
    }
}

pub(crate) struct BackgroundBlur {
    pub scene: wgpu::TextureView,
    size: (u32, u32),
    horizontal_view: wgpu::TextureView,
    blurred: wgpu::TextureView,
    scene_input: wgpu::BindGroup,
    vertical_input: wgpu::BindGroup,
    blurred_input: wgpu::BindGroup,
    pipelines: Deferred<BlurPipelines>,
    look_buffer: wgpu::Buffer,
    look: BlurLook,
}

impl BackgroundBlur {
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        size: (u32, u32),
        pipelines: Deferred<BlurPipelines>,
    ) -> Self {
        let texture = |label, (width, height)| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let scene = texture("menu background", size);
        let blurred = texture("menu blur result", size);
        let horizontal_view = texture(
            "menu blur intermediate",
            (size.0.div_ceil(2), size.1.div_ceil(2)),
        );
        let look = BlurLook::default();
        let look_buffer = wgpu::util::DeviceExt::create_buffer_init(
            device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("menu blur look"),
                contents: bytemuck::cast_slice(&look.uniform()),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            },
        );
        let input = |view: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("menu blur input"),
                layout: &pipelines.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&pipelines.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: look_buffer.as_entire_binding(),
                    },
                ],
            })
        };
        Self {
            scene_input: input(&scene),
            vertical_input: input(&horizontal_view),
            blurred_input: input(&blurred),
            scene,
            size,
            horizontal_view,
            blurred,
            pipelines,
            look_buffer,
            look,
        }
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn set_look(&mut self, queue: &GatedQueue, look: BlurLook) {
        let look = look.clamped();
        if look != self.look {
            self.look = look;
            queue.write_buffer(&self.look_buffer, 0, bytemuck::cast_slice(&look.uniform()));
        }
    }

    pub fn blurred(&self) -> &wgpu::TextureView {
        &self.blurred
    }

    pub fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        output: &wgpu::TextureView,
        full: bool,
        keep_backdrop: bool,
    ) {
        let mut run_pass = |view, pipeline, input| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("menu blur"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, input, &[]);
            pass.draw(0..3, 0..1);
        };
        run_pass(
            &self.horizontal_view,
            &self.pipelines.horizontal,
            &self.scene_input,
        );
        if full && !keep_backdrop {
            run_pass(output, &self.pipelines.vertical, &self.vertical_input);
            return;
        }
        run_pass(
            &self.blurred,
            &self.pipelines.vertical,
            &self.vertical_input,
        );
        let shown = if full {
            &self.blurred_input
        } else {
            &self.scene_input
        };
        run_pass(output, &self.pipelines.copy, shown);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_blur_follows_the_blurriness() {
        assert_eq!(BlurLook::menu(0), None);
        assert_eq!(BlurLook::menu(5), Some(BlurLook::MENU));
        let most = BlurLook::menu(10).map(BlurLook::clamped);
        assert_eq!(most.map(|look| look.radius), Some(8.0));
    }

    #[test]
    fn the_default_look_is_the_existing_menu_blur() {
        let look = BlurLook::default();
        assert_eq!(look.uniform(), [1.0, 0.45, 0.72, 0.0]);
        assert_eq!(look.clamped(), look);
    }

    #[test]
    fn shader_parses_and_validates_with_the_look_uniform() -> Result<(), Box<dyn std::error::Error>>
    {
        use wgpu::naga::valid::{Capabilities, ValidationFlags, Validator};
        let source = include_str!("blur.wgsl");
        let module = wgpu::naga::front::wgsl::parse_str(source)?;
        Validator::new(ValidationFlags::all(), Capabilities::all()).validate(&module)?;
        let names: Vec<_> = module
            .entry_points
            .iter()
            .map(|e| e.name.as_str())
            .collect();
        assert_eq!(
            names,
            [
                "fullscreen",
                "horizontal",
                "vertical",
                "vertical_plain",
                "copy"
            ]
        );
        assert!(source.contains("mix(vec3<f32>(gray), color, look.saturation) * look.brightness"));
        Ok(())
    }

    #[test]
    fn looks_are_clamped_and_reject_bad_numbers() {
        let wild = BlurLook {
            radius: 99.0,
            saturation: f32::NAN,
            brightness: -1.0,
            smooth: false,
        };
        assert_eq!(
            wild.clamped(),
            BlurLook {
                radius: BlurLook::MAX_RADIUS,
                saturation: 0.45,
                brightness: 0.0,
                smooth: false,
            }
        );
    }
}
