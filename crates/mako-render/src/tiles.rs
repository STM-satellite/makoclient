use bytemuck::{Pod, Zeroable};
use glam::{IVec3, Mat4};
use mako_assets::{Image, SheetRect, TILE_SHEET_HEIGHT, TILE_SHEET_WIDTH};

use crate::daylight::FogUniform;
use crate::deferred::Deferred;
use crate::frame_uniforms::{FrameUniforms, Slot};
use crate::queue_gate::GatedQueue;
use crate::tile_mesh::TileVertex;

const VERTEX_SIZE: u64 = std::mem::size_of::<TileVertex>() as u64;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FrameUniform {
    view_proj: [[f32; 4]; 4],
    light: [f32; 4],
    extra: [f32; 4],
    origin: [f32; 4],
}

pub(crate) const TILE_VERTICES: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: VERTEX_SIZE,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &wgpu::vertex_attr_array![
        0 => Float32x3, 1 => Float32x2, 2 => Float32x4, 3 => Float32x2
    ],
};

pub(crate) const TILE_NORMALS: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: std::mem::size_of::<[f32; 4]>() as u64,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &wgpu::vertex_attr_array![4 => Float32x4],
};

struct Stream {
    buffer: Option<wgpu::Buffer>,
    capacity: u64,
    count: u32,
}

impl Stream {
    const fn new() -> Self {
        Self {
            buffer: None,
            capacity: 0,
            count: 0,
        }
    }

    fn upload<T: Pod>(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        label: &str,
        vertices: &[T],
    ) {
        self.count = vertices.len() as u32;
        if vertices.is_empty() {
            return;
        }
        let bytes = bytemuck::cast_slice::<_, u8>(vertices);
        if self.buffer.is_none() || bytes.len() as u64 > self.capacity {
            let capacity = (bytes.len() as u64)
                .next_power_of_two()
                .max(std::mem::size_of::<T>() as u64 * 1024);
            self.buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: capacity,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            self.capacity = capacity;
        }
        if let Some(buffer) = &self.buffer {
            queue.write_buffer(buffer, 0, bytes);
        }
    }

    fn draw_with_normals(&self, pass: &mut wgpu::RenderPass<'_>, normals: &Stream) {
        // A pack can be activated before the client has rebuilt this mesh.
        // Never bind missing or stale attributes in that interval.
        if self.count == 0 || normals.count != self.count {
            return;
        }
        if let Some(buffer) = &normals.buffer {
            pass.set_vertex_buffer(
                1,
                buffer.slice(..u64::from(self.count) * TILE_NORMALS.array_stride),
            );
            self.draw(pass);
        }
    }

    fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if let (Some(buffer), true) = (&self.buffer, self.count > 0) {
            pass.set_vertex_buffer(0, buffer.slice(..self.count as u64 * VERTEX_SIZE));
            pass.draw(0..self.count, 0..1);
        }
    }
}

struct Pipelines {
    opaque: wgpu::RenderPipeline,
    beams: wgpu::RenderPipeline,
}

pub struct TileRenderer {
    pipelines: Deferred<Pipelines>,
    layout: wgpu::BindGroupLayout,
    bind_group: wgpu::BindGroup,
    sheet: wgpu::Texture,
    sheet_view: wgpu::TextureView,
    fog: wgpu::Buffer,
    statics: Stream,
    dynamics: Stream,
    beams: Stream,
    static_normals: Stream,
    dynamic_normals: Stream,
    /// The integer block all tile vertices are relative to (`StaticMesh::origin`).
    origin: IVec3,
}

impl TileRenderer {
    pub fn new(
        device: &wgpu::Device,
        uniforms: &FrameUniforms,
        color_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
    ) -> Self {
        let sheet = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("tile entity sheet"),
            size: wgpu::Extent3d {
                width: TILE_SHEET_WIDTH,
                height: TILE_SHEET_HEIGHT,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = sheet.create_view(&Default::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("tile entity sheet"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let fog = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tile fog"),
            size: std::mem::size_of::<FogUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform_entry = |binding, visibility| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tile entities"),
            entries: &[
                uniform_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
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
                uniform_entry(3, wgpu::ShaderStages::VERTEX_FRAGMENT),
            ],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tile entities"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms
                        .binding(Slot::Tiles, std::mem::size_of::<FrameUniform>() as u64),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: fog.as_entire_binding(),
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tile entities"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipelines = {
            let device = device.clone();
            Deferred::after_first_frame(move || {
                let shader = device.create_shader_module(wgpu::include_wgsl!("tiles.wgsl"));
                let make = |label, vertex, fragment, blend, depth_write| {
                    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                        label: Some(label),
                        layout: Some(&pipeline_layout),
                        vertex: wgpu::VertexState {
                            module: &shader,
                            entry_point: Some(vertex),
                            compilation_options: Default::default(),
                            buffers: &[Some(TILE_VERTICES)],
                        },
                        primitive: wgpu::PrimitiveState::default(),
                        depth_stencil: Some(wgpu::DepthStencilState {
                            format: depth_format,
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
                                write_mask: wgpu::ColorWrites::ALL,
                            })],
                        }),
                        multiview_mask: None,
                        cache: None,
                    })
                };
                let opaque = make("tile entities", "vs_main", "fs_main", None, true);
                let beams = make(
                    "beacon beams",
                    "vs_beam",
                    "fs_beam",
                    Some(wgpu::BlendState::ALPHA_BLENDING),
                    false,
                );
                Pipelines { opaque, beams }
            })
        };
        Self {
            pipelines,
            layout,
            bind_group,
            sheet,
            sheet_view: view,
            fog,
            statics: Stream::new(),
            dynamics: Stream::new(),
            beams: Stream::new(),
            static_normals: Stream::new(),
            dynamic_normals: Stream::new(),
            origin: IVec3::ZERO,
        }
    }

    pub fn set_sheet(&self, queue: &GatedQueue, image: &Image) -> bool {
        if image.width != TILE_SHEET_WIDTH
            || image.height != TILE_SHEET_HEIGHT
            || image.rgba.len() != (image.width * image.height * 4) as usize
        {
            return false;
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.sheet,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &image.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(image.width * 4),
                rows_per_image: Some(image.height),
            },
            wgpu::Extent3d {
                width: image.width,
                height: image.height,
                depth_or_array_layers: 1,
            },
        );
        true
    }

    pub fn set_region(&self, queue: &GatedQueue, rect: SheetRect, image: &Image) -> bool {
        if image.width != rect.width
            || image.height != rect.height
            || rect.x + rect.width > TILE_SHEET_WIDTH
            || rect.y + rect.height > TILE_SHEET_HEIGHT
            || image.rgba.len() != (image.width * image.height * 4) as usize
        {
            return false;
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.sheet,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: rect.x,
                    y: rect.y,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            &image.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(image.width * 4),
                rows_per_image: Some(image.height),
            },
            wgpu::Extent3d {
                width: image.width,
                height: image.height,
                depth_or_array_layers: 1,
            },
        );
        true
    }

    pub fn set_fog(&self, queue: &GatedQueue, fog: &FogUniform) {
        queue.write_buffer(&self.fog, 0, bytemuck::bytes_of(fog));
    }

    /// Uploads the static tile mesh. Its vertices, and those of every
    /// dynamic upload after it, are relative to `origin`.
    pub fn upload_static(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        (opaque, beams): (&[TileVertex], &[TileVertex]),
        origin: IVec3,
    ) {
        self.static_normals.count = 0;
        self.origin = origin;
        self.statics.upload(device, queue, "tile entities", opaque);
        self.beams.upload(device, queue, "beacon beams", beams);
    }

    pub fn upload_dynamic(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        vertices: &[TileVertex],
    ) {
        self.dynamic_normals.count = 0;
        self.dynamics
            .upload(device, queue, "animated tile entities", vertices);
    }

    /// Pair these normals with the static mesh just uploaded. Any subsequent
    /// vertex upload invalidates them, even if the vertex count is unchanged.
    pub(crate) fn upload_static_normals(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        normals: &[[f32; 4]],
    ) {
        self.static_normals
            .upload(device, queue, "tile normals", normals);
    }

    pub(crate) fn upload_dynamic_normals(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        normals: &[[f32; 4]],
    ) {
        self.dynamic_normals
            .upload(device, queue, "animated tile normals", normals);
    }

    pub(crate) fn clear_normals(&mut self) {
        self.static_normals = Stream::new();
        self.dynamic_normals = Stream::new();
    }

    pub fn prepare(
        &self,
        uniforms: &mut FrameUniforms,
        view_proj: &Mat4,
        light: [f32; 4],
        extra: [f32; 4],
    ) {
        if self.statics.count == 0 && self.dynamics.count == 0 && self.beams.count == 0 {
            return;
        }
        let uniform = FrameUniform {
            view_proj: view_proj.to_cols_array_2d(),
            light,
            extra,
            origin: uniforms.offset(self.origin).extend(0.0).to_array(),
        };
        uniforms.set(Slot::Tiles, bytemuck::bytes_of(&uniform));
    }

    pub(crate) fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    pub(crate) fn sheet_view(&self) -> &wgpu::TextureView {
        &self.sheet_view
    }

    fn has_opaque(&self) -> bool {
        self.statics.count > 0 || self.dynamics.count > 0
    }

    pub fn draw_opaque(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.has_opaque() {
            pass.set_pipeline(&self.pipelines.opaque);
            pass.set_bind_group(0, &self.bind_group, &[]);
            self.statics.draw(pass);
            self.dynamics.draw(pass);
        }
    }

    /// Draws with the pipeline of a shader pack, which has the tiles' own bind group at `group`.
    pub(crate) fn draw_opaque_with(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipeline: &wgpu::RenderPipeline,
        group: u32,
    ) {
        if !self.has_opaque() {
            return;
        }
        pass.set_pipeline(pipeline);
        pass.set_bind_group(group, &self.bind_group, &[]);
        self.statics.draw_with_normals(pass, &self.static_normals);
        self.dynamics.draw_with_normals(pass, &self.dynamic_normals);
    }

    pub(crate) fn has_beams(&self) -> bool {
        self.beams.count > 0
    }

    pub fn draw_beams(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.beams.count == 0 {
            return;
        }
        pass.set_pipeline(&self.pipelines.beams);
        pass.set_bind_group(0, &self.bind_group, &[]);
        self.beams.draw(pass);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shader_attribute_is_in_a_separate_stream() {
        assert_eq!(TILE_VERTICES.array_stride, 44);
        assert_eq!(TILE_VERTICES.attributes.len(), 4);
        assert_eq!(TILE_NORMALS.array_stride, 16);
        assert_eq!(TILE_NORMALS.attributes.len(), 1);
        assert_eq!(TILE_NORMALS.attributes[0].shader_location, 4);
        assert_eq!(TILE_NORMALS.attributes[0].offset, 0);
    }
}
