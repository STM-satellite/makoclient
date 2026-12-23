//! The mip levels of `colortex` buffers that a pack turns on with `colortexNMipmapEnabled`, and when they have to
//! be made again.

use std::collections::HashMap;

use super::targets::{COLORS, Turn};
use super::{CLEAR_BLACK, fill};

/// How many levels a texture has down to a single texel.
pub(super) fn level_count((width, height): (u32, u32)) -> u32 {
    width.max(height).max(1).ilog2() + 1
}

/// How one level is made from the one before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Method {
    /// One read with a linear sampler.
    Linear,
    /// Four texels, for formats that the device cannot filter.
    Box,
}

impl Method {
    /// `None` for formats that have no average, like integers and depth.
    fn new(format: wgpu::TextureFormat, features: wgpu::Features) -> Option<Self> {
        match format.sample_type(None, Some(features))? {
            wgpu::TextureSampleType::Float { filterable: true } => Some(Self::Linear),
            wgpu::TextureSampleType::Float { filterable: false } => Some(Self::Box),
            _ => None,
        }
    }
}

struct Maker {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    method: Method,
}

/// The pipelines that make mip levels, by format.
pub(super) struct Mipmaps {
    sampler: wgpu::Sampler,
    makers: HashMap<wgpu::TextureFormat, Maker>,
}

impl Mipmaps {
    pub fn new(
        device: &wgpu::Device,
        formats: impl IntoIterator<Item = wgpu::TextureFormat>,
    ) -> Self {
        let module = device.create_shader_module(wgpu::include_wgsl!("mipmaps.wgsl"));
        let mut makers = HashMap::new();
        for format in formats {
            if let Some(method) = Method::new(format, device.features()) {
                makers
                    .entry(format)
                    .or_insert_with(|| Maker::new(device, &module, format, method));
            }
        }
        Self {
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("colortex mipmaps"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            makers,
        }
    }

    /// What makes the levels of `texture`; `None` if its format cannot have any.
    pub fn chain(&self, device: &wgpu::Device, texture: &wgpu::Texture) -> Option<MipChain> {
        let maker = self.makers.get(&texture.format())?;
        // Each step has views of a single level, as a pass must not read what it draws to.
        let view = |level| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("colortex mip level"),
                base_mip_level: level,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        let steps = (1..texture.mip_level_count()).map(|level| {
            let source = view(level - 1);
            let mut entries = vec![wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&source),
            }];
            if maker.method == Method::Linear {
                entries.push(wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                });
            }
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("colortex mipmaps"),
                layout: &maker.layout,
                entries: &entries,
            });
            (group, view(level))
        });
        Some(MipChain {
            pipeline: maker.pipeline.clone(),
            steps: steps.collect(),
        })
    }
}

impl Maker {
    fn new(
        device: &wgpu::Device,
        module: &wgpu::ShaderModule,
        format: wgpu::TextureFormat,
        method: Method,
    ) -> Self {
        let linear = method == Method::Linear;
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let mut entries = vec![entry(
            0,
            wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: linear },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
        )];
        if linear {
            let filtering = wgpu::SamplerBindingType::Filtering;
            entries.push(entry(1, wgpu::BindingType::Sampler(filtering)));
        }
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("colortex mipmaps"),
            entries: &entries,
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("colortex mipmaps"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("colortex mipmaps"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some(if linear { "fs_linear" } else { "fs_box" }),
                compilation_options: Default::default(),
                targets: &[Some(format.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            layout,
            pipeline,
            method,
        }
    }
}

/// Makes all levels of one texture from its first one.
pub(super) struct MipChain {
    pipeline: wgpu::RenderPipeline,
    /// What each level after the first reads, and the level itself.
    steps: Vec<(wgpu::BindGroup, wgpu::TextureView)>,
}

impl MipChain {
    pub fn make(&self, encoder: &mut wgpu::CommandEncoder) {
        for (group, level) in &self.steps {
            fill(encoder, level, &self.pipeline, &[group], CLEAR_BLACK);
        }
    }
}

/// The `colortex` whose current copy has changed since its mip levels were made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct MipDirty([bool; COLORS]);

impl MipDirty {
    /// For new textures and for the start of a frame, which clears them or goes back to the first copy.
    pub const ALL: Self = Self([true; COLORS]);

    /// Something drew to the current copy of these buffers.
    pub fn drawn(&mut self, buffers: &[usize]) {
        for buffer in buffers {
            self.0[*buffer] = true;
        }
    }

    /// A fullscreen program ran. Where it flipped, the current copy is another one now. What it wrote without a
    /// flip is in the copy nobody reads.
    pub fn turned(&mut self, turn: &Turn<COLORS>) {
        for (dirty, (before, after)) in self.0.iter_mut().zip(turn.fronts.iter().zip(&turn.after)) {
            *dirty |= before != after;
        }
    }

    /// Whether the levels of `buffer` have to be made now, after which they are up to date.
    pub fn take(&mut self, buffer: usize) -> bool {
        std::mem::take(&mut self.0[buffer])
    }
}

#[cfg(test)]
mod tests {
    use mako_shaderpack::Program;
    use mako_shaderpack::layout::TEXTURE_BINDING;

    use super::super::fixtures::{pack, program};
    use super::super::targets::{Plan, color_reads};
    use super::*;

    #[test]
    fn levels_go_down_to_one_texel() {
        for (size, levels) in [
            ((0, 0), 1),
            ((1, 1), 1),
            ((2, 1), 2),
            ((3, 3), 2),
            ((64, 64), 7),
            ((854, 480), 10),
            ((480, 854), 10),
            ((1920, 1080), 11),
            ((1, 4096), 13),
        ] {
            assert_eq!(level_count(size), levels, "{size:?}");
        }
    }

    #[test]
    fn formats_are_averaged_in_the_way_the_device_can() {
        use wgpu::TextureFormat as F;
        let none = wgpu::Features::empty();
        let wide = wgpu::Features::FLOAT32_FILTERABLE;
        for (format, features, expected) in [
            (F::Rgba8Unorm, none, Some(Method::Linear)),
            (F::Rgba16Float, none, Some(Method::Linear)),
            (F::Rg11b10Ufloat, none, Some(Method::Linear)),
            (F::Rgba32Float, none, Some(Method::Box)),
            (F::Rgba32Float, wide, Some(Method::Linear)),
            (F::Rgba32Uint, wide, None),
            (F::R32Sint, wide, None),
        ] {
            assert_eq!(Method::new(format, features), expected, "{format:?}");
        }
    }

    #[test]
    fn both_methods_pass_validation() -> Result<(), String> {
        use wgpu::TextureFormat as F;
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
        let adapter = pollster::block_on(instance.request_adapter(&Default::default()))
            .map_err(|error| error.to_string())?;
        // Without any features, so Rgba32Float cannot be filtered.
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default()))
            .map_err(|error| error.to_string())?;
        super::super::catch(&device, "mipmaps", || {
            let formats = [F::Rgba8Unorm, F::Rgba16Float, F::Rgba32Float, F::Rgba32Uint];
            let mipmaps = Mipmaps::new(&device, formats);
            for (format, size) in formats
                .into_iter()
                .flat_map(|format| [(format, (1, 1)), (format, (85, 48))])
            {
                let texture = device.create_texture(&wgpu::TextureDescriptor {
                    label: None,
                    size: wgpu::Extent3d {
                        width: size.0,
                        height: size.1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: level_count(size),
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                });
                let chain = mipmaps.chain(&device, &texture);
                assert_eq!(chain.is_some(), format != F::Rgba32Uint);
                if let Some(chain) = chain {
                    assert_eq!(chain.steps.len() as u32, level_count(size) - 1);
                    let mut encoder = device.create_command_encoder(&Default::default());
                    chain.make(&mut encoder);
                    queue.submit([encoder.finish()]);
                }
            }
        })
    }

    #[test]
    fn levels_are_made_once_after_every_change() -> Result<(), String> {
        let mut made = pack(vec![
            program(Program::Deferred(0), &[4], &[0]),
            program(Program::Deferred(1), &[1], &[0, 4]),
            program(Program::Composite(0), &[0], &[TEXTURE_BINDING, 4]),
            program(Program::Composite(1), &[4], &[0]),
            program(Program::Final, &[0], &[0, 1, 4]),
        ]);
        made.mipmap_enabled[0] = true;
        made.mipmap_enabled[4] = true;
        // Goes to the copy that `final` does not read.
        let flips = &mut made.properties.flips;
        flips.insert(("composite1".into(), 4), false);
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let plan = Plan::new(&made, &[], format, wgpu::Features::empty())?;
        assert!(plan.mipmaps[0] && plan.mipmaps[4] && !plan.mipmaps[1]);

        let mut dirty = MipDirty::ALL;
        let made_for = |dirty: &mut MipDirty, textures: &[u32]| -> Vec<usize> {
            let reads = color_reads(textures, true);
            let due = reads.filter(|n| plan.mipmaps[*n] && dirty.take(*n));
            due.collect()
        };
        // The solid world.
        dirty.drawn(&[0, 4]);
        assert_eq!(made_for(&mut dirty, &[0]), [0]);
        dirty.turned(&plan.deferred[0]);
        // `deferred` left colortex0 alone, but wrote colortex4.
        assert_eq!(made_for(&mut dirty, &[0, 4]), [4]);
        dirty.turned(&plan.deferred[1]);
        assert_eq!(made_for(&mut dirty, &[0, 4]), Vec::<usize>::new());
        // The translucent world.
        dirty.drawn(&[0]);
        assert_eq!(made_for(&mut dirty, &[TEXTURE_BINDING, 4]), [0]);
        dirty.turned(&plan.composites[0]);
        assert_eq!(made_for(&mut dirty, &[0]), [0]);
        dirty.turned(&plan.composites[1]);
        assert_eq!(made_for(&mut dirty, &[0, 1, 4]), Vec::<usize>::new());
        assert!(dirty.0[1]);
        Ok(())
    }
}
