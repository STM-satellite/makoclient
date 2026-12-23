use bytemuck::{Pod, Zeroable};
use glam::Mat4;
use mako_assets::Image;

use crate::blur::{BackgroundBlur, BlurLook, BlurPipelines};
use crate::deferred::Deferred;
use crate::queue_gate::GatedQueue;

const FACE_COUNT: usize = 6;
const VERTICES_PER_FACE: u32 = 6;
const FOV_Y_DEGREES: f32 = 120.0;
const NEAR: f32 = 0.1;
const FAR: f32 = 10.0;
const YAW_DEGREES_PER_SECOND: f64 = 2.0;
const PITCH_PERIOD_SECONDS: f64 = 60.0;
const PITCH_MAX_DEGREES: f64 = 40.0;
// The 1.21.11 look: a level turn at the same speed, fitted to real frames (run 50950958163,
// within 1 of 255 on average with the menu blur and darkening on top).
const PLAIN_FOV_Y_DEGREES: f32 = 85.0;
const PLAIN_PITCH_DEGREES: f32 = 10.0;

pub fn yaw_degrees(seconds: f64) -> f32 {
    -((seconds * YAW_DEGREES_PER_SECOND) % 360.0) as f32
}

pub fn pitch_degrees(seconds: f64) -> f32 {
    let phase = (seconds % PITCH_PERIOD_SECONDS) / PITCH_PERIOD_SECONDS * std::f64::consts::TAU;
    (PITCH_MAX_DEGREES * 0.5 * (1.0 - phase.cos())) as f32
}

pub fn view_proj(seconds: f64, aspect: f32) -> Mat4 {
    looking(seconds, pitch_degrees(seconds), FOV_Y_DEGREES, aspect)
}

/// The view of the 1.21.11 panorama behind the loading screen.
pub fn plain_view_proj(seconds: f64, aspect: f32) -> Mat4 {
    looking(seconds, PLAIN_PITCH_DEGREES, PLAIN_FOV_Y_DEGREES, aspect)
}

fn looking(seconds: f64, pitch_down: f32, fov_y: f32, aspect: f32) -> Mat4 {
    let yaw = yaw_degrees(seconds).to_radians();
    let pitch = -pitch_down.to_radians();
    let view = Mat4::from_rotation_x(-pitch) * Mat4::from_rotation_y(-yaw);
    Mat4::perspective_rh(fov_y.to_radians(), aspect.max(0.01), NEAR, FAR) * view
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct PanoramaVertex {
    pos: [f32; 3],
    uv: [f32; 2],
}

const VERTEX_SIZE: u64 = std::mem::size_of::<PanoramaVertex>() as u64;

// Faces in jar order: front (north, -z), right (+x), back (+z), left (-x),
// top (+y), bottom (-y). Corners are top-left, top-right, bottom-right,
// bottom-left as seen from inside the cube, so neighbouring edges share UVs.
const FACE_CORNERS: [[[f32; 3]; 4]; FACE_COUNT] = [
    [
        [-1.0, 1.0, -1.0],
        [1.0, 1.0, -1.0],
        [1.0, -1.0, -1.0],
        [-1.0, -1.0, -1.0],
    ],
    [
        [1.0, 1.0, -1.0],
        [1.0, 1.0, 1.0],
        [1.0, -1.0, 1.0],
        [1.0, -1.0, -1.0],
    ],
    [
        [1.0, 1.0, 1.0],
        [-1.0, 1.0, 1.0],
        [-1.0, -1.0, 1.0],
        [1.0, -1.0, 1.0],
    ],
    [
        [-1.0, 1.0, 1.0],
        [-1.0, 1.0, -1.0],
        [-1.0, -1.0, -1.0],
        [-1.0, -1.0, 1.0],
    ],
    [
        [-1.0, 1.0, -1.0],
        [1.0, 1.0, -1.0],
        [1.0, 1.0, 1.0],
        [-1.0, 1.0, 1.0],
    ],
    [
        [-1.0, -1.0, 1.0],
        [1.0, -1.0, 1.0],
        [1.0, -1.0, -1.0],
        [-1.0, -1.0, -1.0],
    ],
];

const FACE_UVS: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];

fn cube_vertices() -> [PanoramaVertex; FACE_COUNT * VERTICES_PER_FACE as usize] {
    let mut out = [PanoramaVertex {
        pos: [0.0; 3],
        uv: [0.0; 2],
    }; FACE_COUNT * VERTICES_PER_FACE as usize];
    for (face, corners) in FACE_CORNERS.iter().enumerate() {
        for (slot, corner) in [0, 1, 2, 0, 2, 3].iter().enumerate() {
            out[face * VERTICES_PER_FACE as usize + slot] = PanoramaVertex {
                pos: corners[*corner],
                uv: FACE_UVS[*corner],
            };
        }
    }
    out
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct PanoramaUniform {
    view_proj: [[f32; 4]; 4],
}

fn valid_image(image: &Image) -> bool {
    image.width > 0
        && image.height > 0
        && (image.width as usize)
            .checked_mul(image.height as usize)
            .and_then(|n| n.checked_mul(4))
            == Some(image.rgba.len())
}

fn face_texture(device: &wgpu::Device, queue: &wgpu::Queue, image: &Image) -> wgpu::TextureView {
    let extent = wgpu::Extent3d {
        width: image.width,
        height: image.height,
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("panorama face"),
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

struct Pipelines {
    cube: wgpu::RenderPipeline,
    overlay: wgpu::RenderPipeline,
}

pub struct PanoramaRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    format: wgpu::TextureFormat,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    vertices: wgpu::Buffer,
    groups: Option<[wgpu::BindGroup; FACE_COUNT]>,
    pipelines: Deferred<Pipelines>,
    blur_pipelines: Deferred<BlurPipelines>,
    blur: Option<BackgroundBlur>,
}

impl PanoramaRenderer {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        color_format: wgpu::TextureFormat,
    ) -> Self {
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("panorama uniform"),
            size: std::mem::size_of::<PanoramaUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let vertices = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("panorama vertices"),
            size: FACE_COUNT as u64 * u64::from(VERTICES_PER_FACE) * VERTEX_SIZE,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&vertices, 0, bytemuck::cast_slice(&cube_vertices()));
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("panorama"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("panorama"),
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
            label: Some("panorama"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipelines = {
            let device = device.clone();
            Deferred::now(move || {
                let shader = device.create_shader_module(wgpu::include_wgsl!("panorama.wgsl"));
                let cube = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("panorama cube"),
                    layout: Some(&pipeline_layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("vs_main"),
                        compilation_options: Default::default(),
                        buffers: &[Some(wgpu::VertexBufferLayout {
                            array_stride: VERTEX_SIZE,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2],
                        })],
                    },
                    primitive: Default::default(),
                    depth_stencil: None,
                    multisample: Default::default(),
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some("fs_main"),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: color_format,
                            blend: None,
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                    }),
                    multiview_mask: None,
                    cache: None,
                });
                let overlay_layout =
                    device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                        label: Some("panorama overlay"),
                        bind_group_layouts: &[],
                        immediate_size: 0,
                    });
                let overlay = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("panorama overlay"),
                    layout: Some(&overlay_layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("overlay_vs"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    primitive: Default::default(),
                    depth_stencil: None,
                    multisample: Default::default(),
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some("overlay_fs"),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: color_format,
                            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                    }),
                    multiview_mask: None,
                    cache: None,
                });
                Pipelines { cube, overlay }
            })
        };
        Self {
            device: device.clone(),
            queue: queue.clone(),
            format: color_format,
            layout,
            sampler,
            uniform,
            vertices,
            groups: None,
            pipelines,
            blur_pipelines: {
                let device = device.clone();
                Deferred::now(move || BlurPipelines::new(&device, color_format, true))
            },
            blur: None,
        }
    }

    pub fn set_textures(&mut self, faces: &[Image; FACE_COUNT]) -> bool {
        if faces.iter().any(|face| !valid_image(face)) {
            return false;
        }
        let views: [wgpu::TextureView; FACE_COUNT] =
            std::array::from_fn(|face| face_texture(&self.device, &self.queue, &faces[face]));
        self.groups = Some(std::array::from_fn(|face| self.group(&views[face])));
        true
    }

    fn group(&self, view: &wgpu::TextureView) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("panorama"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform.as_entire_binding(),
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

    pub fn draw(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        output: &wgpu::TextureView,
        size: (u32, u32),
        view_proj: &Mat4,
        plain: bool,
        queue: &GatedQueue,
    ) {
        if self.groups.is_none() {
            return;
        }
        if self.blur.as_ref().is_none_or(|blur| blur.size() != size) {
            self.blur = Some(BackgroundBlur::new(
                &self.device,
                self.format,
                size,
                self.blur_pipelines.clone(),
            ));
        }
        if let Some(blur) = self.blur.as_mut() {
            blur.set_look(
                queue,
                if plain {
                    BlurLook::MENU
                } else {
                    BlurLook::default()
                },
            );
        }
        let Some(blur) = self.blur.as_ref() else {
            return;
        };
        let Some(groups) = self.groups.as_ref() else {
            return;
        };
        let uniform = PanoramaUniform {
            view_proj: view_proj.to_cols_array_2d(),
        };
        self.queue
            .write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("panorama"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &blur.scene,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipelines.cube);
            pass.set_vertex_buffer(0, self.vertices.slice(..));
            for (face, group) in groups.iter().enumerate() {
                let start = face as u32 * VERTICES_PER_FACE;
                pass.set_bind_group(0, group, &[]);
                pass.draw(start..start + VERTICES_PER_FACE, 0..1);
            }
        }
        blur.draw(encoder, output, true, false);
        // The 1.21.11 screen darkens the panorama itself, with its menu background texture.
        if plain {
            return;
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("panorama overlay"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: output,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipelines.overlay);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;
    use crate::camera::Camera;

    #[test]
    fn yaw_drifts_the_scene_left_at_two_degrees_per_second() {
        assert_eq!(yaw_degrees(0.0), 0.0);
        assert_eq!(yaw_degrees(1.0), -2.0);
        assert_eq!(yaw_degrees(45.0), -90.0);
        assert_eq!(yaw_degrees(90.0), -180.0);
        assert_eq!(yaw_degrees(180.0), 0.0);
        assert_eq!(yaw_degrees(270.0), -180.0);
    }

    #[test]
    fn pitch_swing_stays_between_zero_and_forty_degrees_down() {
        assert_eq!(pitch_degrees(0.0), 0.0);
        assert!((pitch_degrees(15.0) - 20.0).abs() < 1e-3);
        assert!((pitch_degrees(30.0) - 40.0).abs() < 1e-3);
        assert!((pitch_degrees(45.0) - 20.0).abs() < 1e-3);
        assert!(pitch_degrees(60.0).abs() < 1e-3);
        for step in 0..600 {
            let pitch = pitch_degrees(f64::from(step) * 0.1);
            assert!((0.0..=40.0).contains(&pitch));
        }
    }

    #[test]
    fn view_proj_matches_the_camera_convention() {
        let seconds = 12.5;
        let aspect = 16.0 / 9.0;
        let mut camera = Camera::new(
            Vec3::ZERO,
            yaw_degrees(seconds).to_radians(),
            -pitch_degrees(seconds).to_radians(),
        );
        camera.fov_y = FOV_Y_DEGREES.to_radians();
        let expected = camera.sky_view_proj(aspect, NEAR, FAR);
        assert_eq!(
            view_proj(seconds, aspect).to_cols_array(),
            expected.to_cols_array()
        );
    }

    fn noop_device() -> (wgpu::Device, wgpu::Queue) {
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
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        pollster::block_on(adapter.request_device(&Default::default())).unwrap()
    }

    fn face(width: u32, height: u32) -> Image {
        Image {
            width,
            height,
            rgba: vec![128; (width * height * 4) as usize],
        }
    }

    #[test]
    fn builds_and_accepts_six_faces() {
        let (device, queue) = noop_device();
        let mut panorama = PanoramaRenderer::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm);
        let faces = std::array::from_fn(|_| face(2, 2));
        assert!(panorama.set_textures(&faces));
        let mut bad = faces.clone();
        bad[3] = face(0, 2);
        assert!(!panorama.set_textures(&bad));
        let mut short = faces.clone();
        short[5].rgba.pop();
        assert!(!panorama.set_textures(&short));
    }

    #[test]
    fn draws_two_frames_into_a_target() {
        let (device, queue) = noop_device();
        let mut panorama = PanoramaRenderer::new(&device, &queue, wgpu::TextureFormat::Rgba8Unorm);
        assert!(panorama.set_textures(&std::array::from_fn(|_| face(2, 2))));
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("panorama test target"),
            size: wgpu::Extent3d {
                width: 64,
                height: 48,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = target.create_view(&Default::default());
        let gated = GatedQueue::new(queue.clone(), Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        panorama.draw(
            &mut encoder,
            &view,
            (64, 48),
            &view_proj(7.0, 64.0 / 48.0),
            false,
            &gated,
        );
        panorama.draw(
            &mut encoder,
            &view,
            (64, 48),
            &plain_view_proj(8.0, 64.0 / 48.0),
            true,
            &gated,
        );
        queue.submit(Some(encoder.finish()));
    }
}
