use bytemuck::{Pod, Zeroable};
use glam::{IVec3, Mat4, Vec3};
use wgpu::util::DeviceExt;

use crate::daylight::FogUniform;
use crate::deferred::Deferred;
use crate::frame_arena::{ArenaSlice, FrameArena};
use crate::frame_uniforms::{FrameUniforms, Slot, VIEW_UNIFORM_SIZE};
use crate::quad_indices::{QUAD_WINDING, QuadIndices};
use crate::queue_gate::GatedQueue;
use crate::ui::Color;

const EDGE: f32 = 0.03;
const FACE_SHADE: [f32; 6] = [0.6, 1.0, 0.8, 0.8, 0.7, 0.7];
const INITIAL_BOX_QUADS: u32 = 2048;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct BoxVertex {
    pos: [f32; 3],
    color: Color,
}

/// Where lines of a fixed width on screen are seen from.
#[derive(Debug, Clone, Copy)]
pub struct LineView {
    /// Relative to the boxes' origin, like the lines.
    pub eye: Vec3,
    pub forward: Vec3,
    /// World units that one screen pixel covers at depth 1.
    pub per_pixel: f32,
}

const LINE_NEAR: f32 = 0.05;

#[derive(Debug, Default)]
pub struct Boxes {
    vertices: Vec<BoxVertex>,
    origin: IVec3,
}

impl Boxes {
    /// Sets the integer block the boxes pushed here are relative to; zero
    /// means absolute world positions.
    pub fn set_origin(&mut self, origin: IVec3) {
        self.origin = origin;
    }

    pub fn origin(&self) -> IVec3 {
        self.origin
    }

    pub fn clear(&mut self) {
        self.vertices.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.vertices.is_empty()
    }

    pub fn quad_count(&self) -> usize {
        self.vertices.len() / 4
    }

    pub fn index_count(&self) -> usize {
        self.quad_count() * 6
    }

    pub fn push(&mut self, min: Vec3, max: Vec3, color: Color) {
        if !(min.cmplt(max).all() && min.is_finite() && max.is_finite()) {
            return;
        }
        self.cuboid(min, max, color, true);
        let edge = [color[0] * 0.35, color[1] * 0.35, color[2] * 0.35, 1.0];
        self.outline(min, max, edge);
    }

    pub fn wire(&mut self, min: Vec3, max: Vec3, color: Color) {
        if !(min.cmplt(max).all() && min.is_finite() && max.is_finite()) {
            return;
        }
        self.outline(min, max, color);
    }

    pub fn line(&mut self, a: Vec3, b: Vec3, color: Color) {
        if !(a.is_finite() && b.is_finite()) {
            return;
        }
        let e = Vec3::splat(EDGE);
        self.cuboid(a.min(b) - e, a.max(b) + e, color, false);
    }

    /// A line `pixels` wide on screen at any distance: a ribbon turned to the eye, wider in
    /// the world the farther it is.
    pub fn stroke(&mut self, a: Vec3, b: Vec3, view: &LineView, pixels: f32, color: Color) {
        if !(a.is_finite() && b.is_finite()) {
            return;
        }
        let depth = |p: Vec3| (p - view.eye).dot(view.forward);
        let (mut a, mut b) = (a, b);
        let (mut da, mut db) = (depth(a), depth(b));
        if da < LINE_NEAR && db < LINE_NEAR {
            return;
        }
        if da < LINE_NEAR {
            a = a.lerp(b, (LINE_NEAR - da) / (db - da));
            da = LINE_NEAR;
        } else if db < LINE_NEAR {
            b = b.lerp(a, (LINE_NEAR - db) / (da - db));
            db = LINE_NEAR;
        }
        let side = (b - a).cross(a - view.eye).normalize_or_zero() * view.per_pixel * pixels / 2.0;
        for p in [a + side * da, b + side * db, b - side * db, a - side * da] {
            self.vertices.push(BoxVertex {
                pos: p.to_array(),
                color,
            });
        }
    }

    fn outline(&mut self, min: Vec3, max: Vec3, color: Color) {
        let e = Vec3::splat(EDGE);
        for (a, b) in edges(min, max) {
            self.cuboid(a.min(b) - e, a.max(b) + e, color, false);
        }
    }

    fn cuboid(&mut self, min: Vec3, max: Vec3, color: Color, shaded: bool) {
        let c = |x: bool, y: bool, z: bool| {
            Vec3::new(
                if x { max.x } else { min.x },
                if y { max.y } else { min.y },
                if z { max.z } else { min.z },
            )
        };
        let faces = [
            [
                c(false, false, false),
                c(true, false, false),
                c(true, false, true),
                c(false, false, true),
            ],
            [
                c(false, true, false),
                c(false, true, true),
                c(true, true, true),
                c(true, true, false),
            ],
            [
                c(false, false, false),
                c(false, true, false),
                c(true, true, false),
                c(true, false, false),
            ],
            [
                c(false, false, true),
                c(true, false, true),
                c(true, true, true),
                c(false, true, true),
            ],
            [
                c(false, false, false),
                c(false, false, true),
                c(false, true, true),
                c(false, true, false),
            ],
            [
                c(true, false, false),
                c(true, true, false),
                c(true, true, true),
                c(true, false, true),
            ],
        ];
        for (face, shade) in faces.iter().zip(FACE_SHADE) {
            let s = if shaded { shade } else { 1.0 };
            let col = [color[0] * s, color[1] * s, color[2] * s, color[3]];
            for p in face {
                self.vertices.push(BoxVertex {
                    pos: p.to_array(),
                    color: col,
                });
            }
        }
    }
}

fn edges(min: Vec3, max: Vec3) -> [(Vec3, Vec3); 12] {
    let p = |x: bool, y: bool, z: bool| {
        Vec3::new(
            if x { max.x } else { min.x },
            if y { max.y } else { min.y },
            if z { max.z } else { min.z },
        )
    };
    [
        (p(false, false, false), p(true, false, false)),
        (p(false, false, true), p(true, false, true)),
        (p(false, true, false), p(true, true, false)),
        (p(false, true, true), p(true, true, true)),
        (p(false, false, false), p(false, true, false)),
        (p(true, false, false), p(true, true, false)),
        (p(false, false, true), p(false, true, true)),
        (p(true, false, true), p(true, true, true)),
        (p(false, false, false), p(false, false, true)),
        (p(true, false, false), p(true, false, true)),
        (p(false, true, false), p(false, true, true)),
        (p(true, true, false), p(true, true, true)),
    ]
}

pub struct BoxRenderer {
    pipeline: Deferred<wgpu::RenderPipeline>,
    bind_group: wgpu::BindGroup,
    fog: wgpu::Buffer,
    vertices: Option<ArenaSlice>,
    quad_indices: QuadIndices,
    index_count: u32,
}

impl BoxRenderer {
    pub fn new(
        device: &wgpu::Device,
        uniforms: &FrameUniforms,
        color_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
    ) -> Self {
        let fog = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("boxes fog"),
            contents: bytemuck::bytes_of(&FogUniform::disabled()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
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
            label: Some("boxes"),
            entries: &[
                uniform_entry(0, wgpu::ShaderStages::VERTEX),
                uniform_entry(1, wgpu::ShaderStages::VERTEX_FRAGMENT),
            ],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("boxes"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.binding(Slot::Boxes, VIEW_UNIFORM_SIZE),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: fog.as_entire_binding(),
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("boxes"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = {
            let device = device.clone();
            Deferred::after_first_frame(move || {
                let shader = device.create_shader_module(wgpu::include_wgsl!("boxes.wgsl"));
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("boxes"),
                    layout: Some(&pipeline_layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("vs_main"),
                        compilation_options: Default::default(),
                        buffers: &[Some(wgpu::VertexBufferLayout {
                            array_stride: std::mem::size_of::<BoxVertex>() as u64,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4],
                        })],
                    },
                    primitive: Default::default(),
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: depth_format,
                        depth_write_enabled: Some(true),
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
        let quad_indices =
            QuadIndices::new(device, "box quad indices", INITIAL_BOX_QUADS, QUAD_WINDING);
        Self {
            pipeline,
            bind_group,
            fog,
            vertices: None,
            quad_indices,
            index_count: 0,
        }
    }

    pub fn set_fog(&self, queue: &GatedQueue, fog: &FogUniform) {
        queue.write_buffer(&self.fog, 0, bytemuck::bytes_of(fog));
    }

    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        uniforms: &mut FrameUniforms,
        arena: &mut FrameArena,
        view_proj: &Mat4,
        boxes: &Boxes,
    ) {
        self.vertices = None;
        self.index_count = 0;
        if boxes.is_empty() {
            return;
        }
        let origin = uniforms.offset(boxes.origin());
        uniforms.set_view(Slot::Boxes, view_proj, origin);
        let vertices = arena.upload(bytemuck::cast_slice(&boxes.vertices));
        if vertices.is_some() {
            self.quad_indices.ensure(device, boxes.quad_count() as u32);
            self.index_count = boxes.index_count() as u32;
        }
        self.vertices = vertices;
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.index_count == 0 {
            return;
        }
        let Some(vertices) = &self.vertices else {
            return;
        };
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(0, vertices.slice());
        pass.set_index_buffer(
            self.quad_indices.buffer().slice(..),
            wgpu::IndexFormat::Uint32,
        );
        pass.draw_indexed(0..self.index_count, 0, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stroke_grows_with_depth_and_stops_at_the_eye() {
        let view = LineView {
            eye: Vec3::ZERO,
            forward: Vec3::Z,
            per_pixel: 0.01,
        };
        let mut boxes = Boxes::default();
        let color = [1.0; 4];
        boxes.stroke(
            Vec3::new(0.0, 1.0, -3.0),
            Vec3::new(0.0, 1.0, -1.0),
            &view,
            2.0,
            color,
        );
        assert!(boxes.is_empty());
        boxes.stroke(
            Vec3::new(0.0, 1.0, 2.0),
            Vec3::new(0.0, 1.0, 10.0),
            &view,
            2.0,
            color,
        );
        let width = |at: usize, to: usize| {
            (Vec3::from(boxes.vertices[at].pos) - Vec3::from(boxes.vertices[to].pos)).length()
        };
        assert!((width(0, 3) - 0.04).abs() < 1e-5);
        assert!((width(1, 2) - 0.2).abs() < 1e-5);
    }

    /// An entity hitbox built relative to the render origin (in f64) has the
    /// same shape at 898,700 / 93 / 898,745 as at 0,0.
    #[test]
    fn far_boxes_keep_their_shape() {
        let offsets = |feet: glam::DVec3| {
            let origin = (feet + glam::DVec3::new(1.7, 1.62, 2.2)).floor().as_ivec3();
            let mut boxes = Boxes::default();
            boxes.set_origin(origin);
            let at = (feet - origin.as_dvec3()).as_vec3();
            boxes.push(
                at - Vec3::new(0.3, 0.0, 0.3),
                at + Vec3::new(0.3, 1.8, 0.3),
                [1.0; 4],
            );
            boxes
                .vertices
                .iter()
                .map(|v| Vec3::from(v.pos) - at)
                .collect::<Vec<_>>()
        };
        let near = offsets(glam::DVec3::new(0.41, 93.0, 0.77));
        let far = offsets(glam::DVec3::new(898_700.41, 93.0, 898_745.77));
        assert_eq!(near.len(), 13 * 24);
        assert_eq!(near.len(), far.len());
        for (a, b) in near.iter().zip(&far) {
            assert!((*a - *b).abs().max_element() < 1e-3, "{a} vs {b}");
        }
    }

    #[test]
    fn a_box_has_faces_and_outline() {
        let mut boxes = Boxes::default();
        boxes.push(Vec3::ZERO, Vec3::new(0.6, 1.8, 0.6), [0.0, 0.4, 1.0, 1.0]);
        assert_eq!(boxes.vertices.len(), 13 * 24);
        assert_eq!(boxes.index_count(), 13 * 36);
        boxes.push(Vec3::ONE, Vec3::ZERO, [1.0; 4]);
        boxes.push(Vec3::ZERO, Vec3::splat(f32::NAN), [1.0; 4]);
        assert_eq!(boxes.vertices.len(), 13 * 24);
        boxes.clear();
        assert!(boxes.is_empty());
    }
}
