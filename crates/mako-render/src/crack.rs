use bytemuck::{Pod, Zeroable};
use glam::{IVec3, Mat4, Vec3};
use mako_assets::BlockAtlas;

use crate::block_models::{self, Model, ModelSet};
use crate::frame_arena::{ArenaSlice, FrameArena};
use crate::frame_uniforms::{FrameUniforms, Slot};
use crate::queue_gate::GatedQueue;
use crate::vertex::{MODEL_BIAS, MODEL_FRACTION_BITS, POS_SCALE};

pub const STAGES: usize = 10;
pub const MAX_CRACKS: usize = 256;
const MAX_FACE_CRACK_FACES: usize = 256;
const GROW: f32 = 0.001;
const VERTICES_PER_CRACK: usize = 36;
const VERTEX_SIZE: u64 = std::mem::size_of::<CrackVertex>() as u64;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Crack {
    pub block: [i32; 3],
    pub min: Vec3,
    pub max: Vec3,
    pub stage: u8,
    pub model: Option<Model>,
}

/// A crack drawn on a block's own faces, each given as four corners in block
/// units from the block's minimum corner.
#[derive(Debug, Clone, PartialEq)]
pub struct FaceCrack {
    pub block: [i32; 3],
    pub stage: u8,
    pub faces: Vec<[[f32; 3]; 4]>,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CrackVertex {
    position: [f32; 3],
    uv: [f32; 2],
    layer: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CrackUniform {
    view_proj: [[f32; 4]; 4],
    origin: [f32; 4],
}

pub struct CrackRenderer {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    vertices: Option<ArenaSlice>,
    scratch: Vec<CrackVertex>,
    count: u32,
}

fn tile_pixels(atlas: &BlockAtlas, name: &str) -> Option<(u32, u32, u32)> {
    let rect = atlas.tiles.get(name)?;
    let width = atlas.image.width as f32;
    let height = atlas.image.height as f32;
    let x = (rect.u0 * width - 0.5).round();
    let y = (rect.v0 * height - 0.5).round();
    let size = ((rect.u1 - rect.u0) * width + 1.0).round();
    let fits = x >= 0.0
        && y >= 0.0
        && size >= 1.0
        && x + size <= width
        && y + size <= height
        && atlas.image.rgba.len() >= atlas.image.width as usize * atlas.image.height as usize * 4;
    fits.then_some((x as u32, y as u32, size as u32))
}

fn stage_layers(atlas: &BlockAtlas) -> Option<(u32, Vec<u8>)> {
    let mut size = 0;
    let mut tiles = Vec::with_capacity(STAGES);
    for stage in 0..STAGES {
        let (x, y, tile) = tile_pixels(atlas, &format!("destroy_stage_{stage}"))?;
        if size == 0 {
            size = tile;
        } else if size != tile {
            return None;
        }
        tiles.push((x, y));
    }
    let row = size as usize * 4;
    let mut rgba = Vec::with_capacity(row * size as usize * STAGES);
    for (x, y) in tiles {
        for line in 0..size {
            let start = ((y + line) as usize * atlas.image.width as usize + x as usize) * 4;
            rgba.extend_from_slice(atlas.image.rgba.get(start..start + row)?);
        }
    }
    Some((size, rgba))
}

fn face(
    out: &mut Vec<CrackVertex>,
    corners: [Vec3; 4],
    origin: Vec3,
    layer: u32,
    uv: impl Fn(Vec3) -> [f32; 2],
) {
    for index in [0, 1, 2, 0, 2, 3] {
        let position = corners[index];
        out.push(CrackVertex {
            position: position.to_array(),
            uv: uv(position - origin),
            layer,
        });
    }
}

/// The texture coordinates of a flat face: the destroy texture is projected along the face's
/// normal, so a face looking north reads mirrored against one looking south, as the real
/// client's block faces do. Measured on north, west, east, south, top and bottom faces.
fn planar_uv(corners: &[Vec3; 4]) -> impl Fn(Vec3) -> [f32; 2] + use<> {
    let normal = (corners[2] - corners[0]).cross(corners[3] - corners[1]);
    let axis = face_axis(corners);
    let positive = match axis {
        0 => normal.x >= 0.0,
        1 => normal.y >= 0.0,
        _ => normal.z >= 0.0,
    };
    move |l: Vec3| match (axis, positive) {
        (1, true) => [l.x, l.z],
        (1, false) => [l.x, 1.0 - l.z],
        (2, true) => [l.x, 1.0 - l.y],
        (2, false) => [1.0 - l.x, 1.0 - l.y],
        (_, true) => [l.z, 1.0 - l.y],
        (_, false) => [1.0 - l.z, 1.0 - l.y],
    }
}

/// `base` is the integer block the vertices are relative to.
fn push_box(out: &mut Vec<CrackVertex>, crack: &Crack, base: IVec3) {
    let grow = Vec3::splat(GROW);
    let block = IVec3::from_array(crack.block);
    let origin = (block - base).as_vec3();
    // `min`/`max` are world positions: move them next to `origin` through the
    // block's own (exact) corner.
    let shift = origin - block.as_vec3();
    let (lo, hi) = (crack.min + shift - grow, crack.max + shift + grow);
    let layer = u32::from(crack.stage);
    let at = |x: f32, y: f32, z: f32| Vec3::new(x, y, z);
    let quad = |out: &mut Vec<CrackVertex>, corners: [Vec3; 4]| {
        face(
            out,
            corners,
            origin,
            layer,
            planar_uv(&corners.map(|c| c - origin)),
        );
    };
    quad(
        out,
        [
            at(hi.x, lo.y, hi.z),
            at(hi.x, lo.y, lo.z),
            at(hi.x, hi.y, lo.z),
            at(hi.x, hi.y, hi.z),
        ],
    );
    quad(
        out,
        [
            at(lo.x, lo.y, lo.z),
            at(lo.x, lo.y, hi.z),
            at(lo.x, hi.y, hi.z),
            at(lo.x, hi.y, lo.z),
        ],
    );
    quad(
        out,
        [
            at(lo.x, lo.y, hi.z),
            at(hi.x, lo.y, hi.z),
            at(hi.x, hi.y, hi.z),
            at(lo.x, hi.y, hi.z),
        ],
    );
    quad(
        out,
        [
            at(hi.x, lo.y, lo.z),
            at(lo.x, lo.y, lo.z),
            at(lo.x, hi.y, lo.z),
            at(hi.x, hi.y, lo.z),
        ],
    );
    quad(
        out,
        [
            at(lo.x, hi.y, hi.z),
            at(hi.x, hi.y, hi.z),
            at(hi.x, hi.y, lo.z),
            at(lo.x, hi.y, lo.z),
        ],
    );
    quad(
        out,
        [
            at(lo.x, lo.y, lo.z),
            at(hi.x, lo.y, lo.z),
            at(hi.x, lo.y, hi.z),
            at(lo.x, lo.y, hi.z),
        ],
    );
}

fn push_model(
    out: &mut Vec<CrackVertex>,
    crack: &Crack,
    (set, model): (&ModelSet, &Model),
    base: IVec3,
) {
    let origin = (IVec3::from_array(crack.block) - base).as_vec3();
    let layer = u32::from(crack.stage);
    let bias = MODEL_BIAS as f32;
    let scale = (POS_SCALE << MODEL_FRACTION_BITS) as f32;
    for quad in set.quads(model) {
        let corners = quad.corners.map(|c| {
            Vec3::new(
                (f32::from(c[0]) - bias) / scale,
                (f32::from(c[1]) - bias) / scale,
                (f32::from(c[2]) - bias) / scale,
            ) + origin
        });
        face(
            out,
            corners,
            origin,
            layer,
            planar_uv(&corners.map(|c| c - origin)),
        );
    }
}

/// The axis a face is perpendicular to, from its diagonals so that a slanted
/// plane picks the axis it leans towards most.
fn face_axis(corners: &[Vec3; 4]) -> usize {
    let normal = (corners[2] - corners[0])
        .cross(corners[3] - corners[1])
        .abs();
    if normal.y >= normal.x && normal.y >= normal.z {
        1
    } else if normal.z >= normal.x {
        2
    } else {
        0
    }
}

fn push_faces(out: &mut Vec<CrackVertex>, crack: &FaceCrack, base: IVec3) {
    let origin = (IVec3::from_array(crack.block) - base).as_vec3();
    let layer = u32::from(crack.stage);
    for face_corners in crack.faces.iter().take(MAX_FACE_CRACK_FACES) {
        let local = face_corners.map(Vec3::from_array);
        let corners = local.map(|c| c + origin);
        face(out, corners, origin, layer, planar_uv(&local));
    }
}

fn usable(crack: &Crack) -> bool {
    usize::from(crack.stage) < STAGES
        && crack.min.is_finite()
        && crack.max.is_finite()
        && crack.min.cmple(crack.max).all()
}

impl CrackRenderer {
    pub fn new(
        device: &wgpu::Device,
        uniforms: &FrameUniforms,
        queue: &GatedQueue,
        atlas: &BlockAtlas,
        color_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
    ) -> Option<Self> {
        let Some((size, rgba)) = stage_layers(atlas) else {
            log::warn!("destroy stage textures are missing, block cracks are not drawn");
            return None;
        };
        let extent = wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: STAGES as u32,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("crack stages"),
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
            &rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size * 4),
                rows_per_image: Some(size),
            },
            extent,
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("crack nearest"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("crack"),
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
                        view_dimension: wgpu::TextureViewDimension::D2Array,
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
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("crack"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms
                        .binding(Slot::Cracks, std::mem::size_of::<CrackUniform>() as u64),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("crack"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::include_wgsl!("crack.wgsl"));
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("crack"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: VERTEX_SIZE,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x3,
                        1 => Float32x2,
                        2 => Uint32,
                    ],
                })],
            },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: depth_format,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: wgpu::DepthBiasState {
                    constant: -3,
                    slope_scale: -3.0,
                    clamp: 0.0,
                },
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::Dst,
                            dst_factor: wgpu::BlendFactor::Src,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::Zero,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Some(Self {
            pipeline,
            bind_group,
            vertices: None,
            scratch: Vec::with_capacity(MAX_CRACKS * VERTICES_PER_CRACK),
            count: 0,
        })
    }

    pub fn prepare(
        &mut self,
        uniforms: &mut FrameUniforms,
        arena: &mut FrameArena,
        view_proj: &Mat4,
        cracks: &[Crack],
        face_cracks: &[FaceCrack],
    ) {
        self.scratch.clear();
        self.vertices = None;
        // Built relative to the render origin from integer block positions,
        // so the shader subtracts nothing and far cracks stay precise.
        let base = uniforms.render_origin();
        for crack in cracks.iter().filter(|crack| usable(crack)).take(MAX_CRACKS) {
            match (&crack.model, block_models::installed()) {
                (Some(model), Some(set)) => {
                    push_model(&mut self.scratch, crack, (set, model), base);
                }
                _ => push_box(&mut self.scratch, crack, base),
            }
        }
        for crack in face_cracks
            .iter()
            .filter(|crack| usize::from(crack.stage) < STAGES)
            .take(MAX_CRACKS)
        {
            push_faces(&mut self.scratch, crack, base);
        }
        self.count = self.scratch.len() as u32;
        if self.scratch.is_empty() {
            return;
        }
        self.vertices = arena.upload(bytemuck::cast_slice(&self.scratch));
        if self.vertices.is_none() {
            self.count = 0;
            return;
        }
        let uniform = CrackUniform {
            view_proj: view_proj.to_cols_array_2d(),
            origin: [0.0; 4],
        };
        uniforms.set(Slot::Cracks, bytemuck::bytes_of(&uniform));
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        let Some(vertices) = &self.vertices else {
            return;
        };
        if self.count == 0 {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(0, vertices.slice());
        pass.draw(0..self.count, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use mako_assets::{Image, UvRect};

    use super::*;

    fn atlas(stages: usize, tile: u32) -> BlockAtlas {
        let side = 8 * tile;
        let mut rgba = vec![0u8; (side * side * 4) as usize];
        let mut tiles = HashMap::new();
        for index in 0..stages as u32 {
            let (cx, cy) = (index % 8, index / 8);
            let (x0, y0) = (cx * tile, cy * tile);
            for y in 0..tile {
                for x in 0..tile {
                    let at = (((y0 + y) * side + x0 + x) * 4) as usize;
                    rgba[at..at + 4].copy_from_slice(&[index as u8 + 1, 0, 0, 255]);
                }
            }
            tiles.insert(
                format!("destroy_stage_{index}"),
                UvRect {
                    u0: (x0 as f32 + 0.5) / side as f32,
                    v0: (y0 as f32 + 0.5) / side as f32,
                    u1: ((x0 + tile) as f32 - 0.5) / side as f32,
                    v1: ((y0 + tile) as f32 - 0.5) / side as f32,
                },
            );
        }
        BlockAtlas {
            image: Image {
                width: side,
                height: side,
                rgba,
            },
            tiles,
            normals: None,
            specular: None,
        }
    }

    fn crack(stage: u8) -> Crack {
        Crack {
            block: [3, 64, -2],
            min: Vec3::new(3.0, 64.0, -2.0),
            max: Vec3::new(4.0, 65.0, -1.0),
            stage,
            model: None,
        }
    }

    #[test]
    fn stage_textures_are_cropped_in_order() {
        let (size, rgba) = stage_layers(&atlas(STAGES, 16)).unwrap();
        assert_eq!(size, 16);
        let layer = (size * size * 4) as usize;
        assert_eq!(rgba.len(), layer * STAGES);
        for stage in 0..STAGES {
            assert_eq!(rgba[stage * layer], stage as u8 + 1, "{stage}");
            assert_eq!(rgba[(stage + 1) * layer - 4], stage as u8 + 1, "{stage}");
        }
    }

    #[test]
    fn missing_stage_textures_disable_the_cracks() {
        assert!(stage_layers(&atlas(STAGES - 1, 16)).is_none());
        assert!(stage_layers(&atlas(0, 16)).is_none());
    }

    #[test]
    fn face_cracks_pick_the_axis_a_face_is_perpendicular_to() {
        let top = [[0, 1, 0], [0, 1, 1], [1, 1, 1], [1, 1, 0]]
            .map(|c| Vec3::new(c[0] as f32, c[1] as f32, c[2] as f32));
        let east = [[1, 0, 0], [1, 1, 0], [1, 1, 1], [1, 0, 1]]
            .map(|c| Vec3::new(c[0] as f32, c[1] as f32, c[2] as f32));
        let slanted = [
            Vec3::new(0.3, 0.0, 0.1),
            Vec3::new(0.3, 1.0, 0.1),
            Vec3::new(0.7, 1.0, 0.9),
            Vec3::new(0.7, 0.0, 0.9),
        ];
        assert_eq!(face_axis(&top), 1);
        assert_eq!(face_axis(&east), 0);
        assert_eq!(face_axis(&slanted), 0);
    }

    #[test]
    fn face_cracks_draw_two_triangles_per_face_at_the_block() {
        let mut out = Vec::new();
        let crack = FaceCrack {
            block: [3, 64, -2],
            stage: 4,
            faces: vec![
                [
                    [0.0, 0.5, 0.0],
                    [0.0, 0.5, 1.0],
                    [1.0, 0.5, 1.0],
                    [1.0, 0.5, 0.0]
                ];
                3
            ],
        };
        push_faces(&mut out, &crack, IVec3::ZERO);
        assert_eq!(out.len(), 18);
        assert!(out.iter().all(|v| v.layer == 4 && v.position[1] == 64.5));
        assert_eq!(out[0].position, [3.0, 64.5, -2.0]);
        assert_eq!(out[0].uv, [0.0, 0.0]);
        assert_eq!(out[2].uv, [1.0, 1.0]);
    }

    #[test]
    fn a_model_block_gets_its_own_quads_instead_of_the_box() {
        let mut files: HashMap<String, Vec<u8>> = HashMap::new();
        files.insert(
            "assets/minecraft/blockstates/torch.json".into(),
            br#"{"variants": {"facing=up": {"model": "torch_up"}}}"#.to_vec(),
        );
        files.insert(
            "assets/minecraft/models/block/torch_up.json".into(),
            br##"{"textures": {"t": "blocks/torch_on"}, "elements": [{
                "from": [7, 0, 7], "to": [9, 10, 9],
                "faces": {"up": {"texture": "#t"}, "east": {"texture": "#t"}}}]}"##
                .to_vec(),
        );
        let set = ModelSet::build(&mut |path| files.get(path).cloned());
        let model = set
            .model(mako_world::BlockState::new(50, 5), 0)
            .copied()
            .unwrap();
        let mut out = Vec::new();
        push_model(&mut out, &crack(3), (&set, &model), IVec3::ZERO);
        assert_eq!(out.len(), 12);
        assert!(out.iter().all(|v| v.layer == 3));
        for v in &out {
            let [x, y, z] = v.position;
            assert!((3.0 + 7.0 / 16.0..=3.0 + 9.0 / 16.0).contains(&x));
            assert!((64.0..=64.0 + 10.0 / 16.0).contains(&y));
            assert!((-2.0 + 7.0 / 16.0..=-2.0 + 9.0 / 16.0).contains(&z));
        }
        let top = out
            .iter()
            .take(6)
            .all(|v| v.position[1] == 64.0 + 10.0 / 16.0);
        let up = if top { &out[..6] } else { &out[6..] };
        assert!(
            up.iter()
                .all(|v| (0.0..=1.0).contains(&v.uv[0]) && (0.0..=1.0).contains(&v.uv[1]))
        );
    }

    #[test]
    fn a_box_makes_six_faces_with_local_texture_coordinates() {
        let mut out = Vec::new();
        push_box(&mut out, &crack(4), IVec3::ZERO);
        assert_eq!(out.len(), VERTICES_PER_CRACK);
        assert!(out.iter().all(|v| v.layer == 4));
        assert!(
            out.iter()
                .all(|v| v.uv.iter().all(|c| (-0.01..=1.01).contains(c)))
        );
        let top = &out[24..30];
        assert!(top.iter().all(|v| v.position[1] > 64.9));
    }

    #[test]
    fn unusable_cracks_are_rejected() {
        assert!(usable(&crack(9)));
        assert!(!usable(&crack(10)));
        let mut bad = crack(0);
        bad.max = Vec3::new(f32::NAN, 65.0, -1.0);
        assert!(!usable(&bad));
        let mut inverted = crack(0);
        inverted.min = Vec3::new(5.0, 64.0, -2.0);
        assert!(!usable(&inverted));
    }
}
