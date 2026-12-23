use bytemuck::{Pod, Zeroable};
use glam::{IVec3, Mat3, Mat4, Vec3};
use mako_assets::{BlockAtlas, GUI_ICONS_EXTRA_TOP, Image};
use mako_world::BlockState;
use mako_world::blocks::render_tables;

use crate::daylight::FogUniform;
use crate::deferred::Deferred;
use crate::entities::{ENTITY_ICONS_TOP, GUI_TOP, SHEET_HEIGHT, SHEET_WIDTH};
use crate::frame_arena::{ArenaSlice, FrameArena};
use crate::frame_uniforms::{FrameUniforms, Slot, slot_binding};
use crate::queue_gate::GatedQueue;
use crate::world_renderer::MAX_TILES;

pub const MAX_PARTICLES: usize = 4096;
const INSTANCE_SIZE: u64 = std::mem::size_of::<ParticleInstance>() as u64;
/// How many textures particles are from: the sheet, the block atlas, the items and the footprint.
pub(crate) const LAYERS: usize = 4;
/// Of what the pipelines let through; anything fainter is not drawn.
pub(crate) const PARTICLE_ALPHA_TEST: f32 = 0.004;

/// What the particle pipelines take: a strip of four vertices for each instance.
pub(crate) const PARTICLE_INSTANCES: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: INSTANCE_SIZE,
    step_mode: wgpu::VertexStepMode::Instance,
    attributes: &wgpu::vertex_attr_array![
        0 => Float32x3,
        1 => Float32,
        2 => Float32x4,
        3 => Unorm8x4,
        4 => Unorm8x4,
    ],
};

/// How a shader pack draws the particles.
pub(crate) struct PackParticles<'a> {
    pub pipeline: &'a wgpu::RenderPipeline,
    /// Where the pipeline has the particles' own bind group.
    pub group: u32,
    /// The pack's bind group for each layer, and where the pipeline has it.
    pub textures: &'a [wgpu::BindGroup],
    pub textures_group: u32,
}

pub fn item_icon_uv(icon: [f32; 3]) -> [f32; 4] {
    let (w, h) = (SHEET_WIDTH as f32, SHEET_HEIGHT as f32);
    let y = if icon[1] >= GUI_ICONS_EXTRA_TOP as f32 {
        ENTITY_ICONS_TOP as f32 + (icon[1] - GUI_ICONS_EXTRA_TOP as f32)
    } else {
        GUI_TOP as f32 + icon[1]
    };
    let span = icon[2];
    [icon[0] / w, y / h, (icon[0] + span) / w, (y + span) / h]
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct ParticleInstance {
    pub position: [f32; 3],
    pub half_size: f32,
    pub uv: [f32; 4],
    pub color: [u8; 4],
    pub light: [u8; 4],
}

impl ParticleInstance {
    pub fn lit(sky: u8, block: u8) -> [u8; 4] {
        [sky.min(15) * 17, block.min(15) * 17, 0, 0]
    }

    pub const FULL_BRIGHT: [u8; 4] = [255, 255, 255, 0];

    /// Turns a square that faces the camera by `roll` radians: the last byte, 1 to 127 for a
    /// turn (under half, so it is never read as `flat`), 0 for none.
    pub fn turned(mut light: [u8; 4], roll: f32) -> [u8; 4] {
        let turn = (roll / std::f32::consts::TAU).rem_euclid(1.0);
        light[3] = 1 + (turn * 126.0).round() as u8;
        light
    }

    pub fn flat(mut light: [u8; 4]) -> [u8; 4] {
        light[3] = 255;
        light
    }
}

#[cfg(test)]
#[test]
fn a_turned_square_is_never_taken_for_a_flat_one() {
    for step in 0..1000 {
        let light = ParticleInstance::turned([9, 8, 0, 0], step as f32 * 0.05 - 20.0);
        assert!((1..=127).contains(&light[3]), "{}", light[3]);
    }
    assert_eq!(ParticleInstance::turned([0; 4], 0.0)[3], 1);
}

#[derive(Debug, Default)]
pub struct ParticleBatch {
    pub sheet: Vec<ParticleInstance>,
    pub blocks: Vec<ParticleInstance>,
    pub items: Vec<ParticleInstance>,
    pub footprints: Vec<ParticleInstance>,
    /// The integer block particle positions are relative to; zero means
    /// absolute world positions. `clear` keeps it.
    pub origin: IVec3,
}

impl ParticleBatch {
    pub fn clear(&mut self) {
        self.sheet.clear();
        self.blocks.clear();
        self.items.clear();
        self.footprints.clear();
    }

    pub fn len(&self) -> usize {
        self.sheet.len() + self.blocks.len() + self.items.len() + self.footprints.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn layers(&self) -> [&[ParticleInstance]; LAYERS] {
        [&self.sheet, &self.blocks, &self.items, &self.footprints]
    }
}

pub struct BlockTiles {
    rects: Vec<[f32; 4]>,
}

impl BlockTiles {
    pub fn new(atlas: &BlockAtlas) -> Self {
        let tables = render_tables();
        let (first_extra, extras) = crate::block_models::installed().map_or((0, &[][..]), |set| {
            (set.first_extra_tile(), set.extra_textures())
        });
        let named = tables.texture_names().iter().enumerate().chain(
            extras
                .iter()
                .enumerate()
                .map(|(i, name)| (first_extra + i, name)),
        );
        let total = tables.texture_names().len().max(first_extra + extras.len());
        let mut rects = vec![[0.0; 4]; total.min(MAX_TILES)];
        for (i, name) in named {
            if let (Some(r), Some(slot)) = (atlas.tiles.get(name), rects.get_mut(i)) {
                *slot = [r.u0, r.v0, r.u1, r.v1];
            }
        }
        Self { rects }
    }

    pub fn rect(&self, state: BlockState) -> Option<[f32; 4]> {
        let tile = crate::block_models::installed()
            .and_then(|set| set.particle_tile(state))
            .unwrap_or_else(|| render_tables().state(state).particle);
        self.rects
            .get(usize::from(tile))
            .copied()
            .filter(|r| r[2] > r[0])
    }

    pub fn named(&self, name: &str) -> Option<[f32; 4]> {
        let id = usize::from(render_tables().texture_id(name)?);
        self.rects.get(id).copied().filter(|r| r[2] > r[0])
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FrameUniform {
    view_proj: [[f32; 4]; 4],
    right: [f32; 4],
    up: [f32; 4],
    light: [f32; 4],
    fog: FogUniform,
    extra: [f32; 4],
    origin: [f32; 4],
}

pub struct ParticleRenderer {
    pipeline: Deferred<wgpu::RenderPipeline>,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    instances: [Option<ArenaSlice>; LAYERS],
    groups: [Option<wgpu::BindGroup>; LAYERS],
    views: [Option<wgpu::TextureView>; LAYERS],
    counts: [u32; LAYERS],
}

const SHEET: usize = 0;
pub(crate) const ATLAS: usize = 1;
const ITEMS: usize = 2;
const FOOTPRINT: usize = 3;

impl ParticleRenderer {
    pub fn new(
        device: &wgpu::Device,
        uniforms: &FrameUniforms,
        color_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
    ) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("particles"),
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
            label: Some("particles"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = {
            let device = device.clone();
            Deferred::after_first_frame(move || {
                let shader = device.create_shader_module(wgpu::include_wgsl!("particles.wgsl"));
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("particles"),
                    layout: Some(&pipeline_layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("vs_main"),
                        compilation_options: Default::default(),
                        buffers: &[Some(PARTICLE_INSTANCES)],
                    },
                    primitive: wgpu::PrimitiveState {
                        topology: wgpu::PrimitiveTopology::TriangleStrip,
                        ..Default::default()
                    },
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
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("particles"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        Self {
            pipeline,
            layout,
            sampler,
            uniform: uniforms.buffer().clone(),
            instances: [None, None, None, None],
            groups: [None, None, None, None],
            views: [None, None, None, None],
            counts: [0; LAYERS],
        }
    }

    fn group(&self, device: &wgpu::Device, view: &wgpu::TextureView) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("particles"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: slot_binding(
                        &self.uniform,
                        Slot::Particles,
                        std::mem::size_of::<FrameUniform>() as u64,
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        })
    }

    fn set_layer(&mut self, device: &wgpu::Device, layer: usize, view: &wgpu::TextureView) {
        self.groups[layer] = Some(self.group(device, view));
        self.views[layer] = Some(view.clone());
    }

    pub fn set_atlas(&mut self, device: &wgpu::Device, atlas_view: &wgpu::TextureView) {
        self.set_layer(device, ATLAS, atlas_view);
    }

    pub fn set_items(&mut self, device: &wgpu::Device, sheet_view: &wgpu::TextureView) {
        self.set_layer(device, ITEMS, sheet_view);
    }

    pub fn set_sheet(&mut self, device: &wgpu::Device, queue: &GatedQueue, image: &Image) -> bool {
        self.upload(device, queue, image, SHEET)
    }

    pub fn set_footprint(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        image: &Image,
    ) -> bool {
        self.upload(device, queue, image, FOOTPRINT)
    }

    fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        image: &Image,
        layer: usize,
    ) -> bool {
        let expected = image.width as usize * image.height as usize * 4;
        if image.width == 0 || image.height == 0 || image.rgba.len() != expected {
            return false;
        }
        let extent = wgpu::Extent3d {
            width: image.width,
            height: image.height,
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("particle sheet"),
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
        self.set_layer(device, layer, &texture.create_view(&Default::default()));
        true
    }

    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        uniforms: &mut FrameUniforms,
        arena: &mut FrameArena,
        camera: &crate::Camera,
        view_proj: &Mat4,
        [light, extra]: [[f32; 4]; 2],
        fog: &FogUniform,
        batch: &ParticleBatch,
    ) {
        profiling::scope!("particles prepare");
        let layers = batch
            .layers()
            .map(|layer| &layer[..layer.len().min(MAX_PARTICLES)]);
        self.counts = [0; LAYERS];
        self.instances = [None, None, None, None];
        if layers.iter().all(|layer| layer.is_empty()) {
            return;
        }
        let rotation = Mat3::from_rotation_y(camera.yaw) * Mat3::from_rotation_x(camera.pitch);
        let right: Vec3 = rotation * Vec3::X;
        let up: Vec3 = rotation * Vec3::Y;
        let uniform = FrameUniform {
            view_proj: view_proj.to_cols_array_2d(),
            right: right.extend(0.0).to_array(),
            up: up.extend(0.0).to_array(),
            light,
            fog: *fog,
            extra,
            origin: uniforms.offset(batch.origin).extend(0.0).to_array(),
        };
        uniforms.set(Slot::Particles, bytemuck::bytes_of(&uniform));
        for (index, layer) in layers.into_iter().enumerate() {
            if layer.is_empty() {
                continue;
            }
            self.instances[index] = arena.upload(bytemuck::cast_slice(layer));
            if self.instances[index].is_some() {
                self.counts[index] = layer.len() as u32;
            }
        }
    }

    pub(crate) fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    /// The texture of each layer, where there is one.
    pub(crate) fn views(&self) -> &[Option<wgpu::TextureView>; LAYERS] {
        &self.views
    }

    pub(crate) fn is_active(&self) -> bool {
        self.counts.iter().any(|count| *count > 0)
    }

    /// Draws with a pipeline of a shader pack, whose globals have to be bound already.
    pub(crate) fn draw_pack(&self, pass: &mut wgpu::RenderPass<'_>, look: &PackParticles<'_>) {
        pass.set_pipeline(look.pipeline);
        let layers = self.groups.iter().zip(&self.instances).zip(&self.counts);
        for (((group, instances), &count), textures) in layers.zip(look.textures) {
            let (Some(group), Some(instances), true) = (group, instances, count > 0) else {
                continue;
            };
            pass.set_bind_group(look.textures_group, textures, &[]);
            pass.set_bind_group(look.group, group, &[]);
            pass.set_vertex_buffer(0, instances.slice());
            pass.draw(0..4, 0..count);
        }
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        let mut bound = false;
        for ((group, instances), &count) in
            self.groups.iter().zip(&self.instances).zip(&self.counts)
        {
            let (Some(group), Some(instances)) = (group, instances) else {
                continue;
            };
            if count == 0 {
                continue;
            }
            if !bound {
                pass.set_pipeline(&self.pipeline);
                bound = true;
            }
            pass.set_bind_group(0, group, &[]);
            pass.set_vertex_buffer(0, instances.slice());
            pass.draw(0..4, 0..count);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_tiles_give_each_block_its_own_particle_tile() {
        let atlas = crate::checker_atlas();
        let tiles = BlockTiles::new(&atlas);
        let rect = |name: &str| {
            let r = atlas.tiles[name];
            Some([r.u0, r.v0, r.u1, r.v1])
        };
        for (id, meta, name) in [
            (1, 0, "stone"),
            (2, 0, "dirt"),
            (12, 0, "sand"),
            (17, 0, "log_oak"),
            (18, 0, "leaves_oak"),
            (20, 0, "glass"),
            (16, 0, "coal_ore"),
        ] {
            assert_eq!(tiles.rect(BlockState::new(id, meta)), rect(name), "{name}");
        }
        assert_eq!(tiles.rect(BlockState::AIR), None);
    }

    #[test]
    fn instance_is_forty_bytes() {
        assert_eq!(std::mem::size_of::<ParticleInstance>(), 40);
    }

    #[test]
    fn light_bytes_cover_the_full_range() {
        assert_eq!(ParticleInstance::lit(15, 0), [255, 0, 0, 0]);
        assert_eq!(ParticleInstance::lit(99, 3), [255, 51, 0, 0]);
        assert_eq!(ParticleInstance::flat([1, 2, 0, 0]), [1, 2, 0, 255]);
    }

    #[test]
    fn item_icons_map_into_the_gui_part_of_the_entity_sheet() {
        let uv = item_icon_uv([17.0, 769.0, 16.0]);
        assert_eq!(uv[0] * SHEET_WIDTH as f32, 17.0);
        assert_eq!(uv[1] * SHEET_HEIGHT as f32, (GUI_TOP + 769) as f32);
        assert_eq!((uv[2] - uv[0]) * SHEET_WIDTH as f32, 16.0);
    }
}
