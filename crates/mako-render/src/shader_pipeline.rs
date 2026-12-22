use std::borrow::Cow;
use std::num::NonZeroU64;
use std::sync::Arc;

use glam::{DVec3, IVec3, Mat4};
use mako_mods::shader_pack::{Pass, Program, ProgramSet, TargetFormat};

use crate::glsl::ShaderPlayer;
use crate::queue_gate::GatedQueue;

pub(crate) const POSITION_WRAP: f64 = 1_000_024.0;
pub(crate) const COUNTER_WRAP: f64 = 3600.0;
pub(crate) const FRAME_WRAP: u32 = 720_720;
pub(crate) const DAY_TICKS: f64 = 24_000.0;
const WETNESS_HALF_LIFE: f32 = 20.0;
const GLOBALS_BYTES: u64 = size_of::<MakoPackGlobals>() as u64;

/// The pack to run and what the game knows about this frame.
#[derive(Debug, Clone)]
pub struct ShaderFrame {
    pub programs: Arc<ProgramSet>,
    pub strength: f32,
    pub debug_view: bool,
    /// Where the player stands; `cameraPosition` in OptiFine packs, as in 1.8.9.
    pub feet: DVec3,
    pub player: ShaderPlayer,
}

/// `view` maps positions relative to `render_origin`; clip space depth is 0 to 1.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct MakoPackGlobals {
    pub view: [[f32; 4]; 4],
    pub view_inv: [[f32; 4]; 4],
    pub proj: [[f32; 4]; 4],
    pub proj_inv: [[f32; 4]; 4],
    pub camera_pos: [f32; 4],
    pub render_origin: [f32; 4],
    pub screen_size: [f32; 4],
    pub time: [f32; 4],
    pub fog_color: [f32; 4],
    pub env: [f32; 4],
}

pub(crate) struct FrameState {
    pub view: Mat4,
    pub proj: Mat4,
    pub feet: DVec3,
    pub origin: IVec3,
    pub seconds: f64,
    pub world_time: f64,
    pub celestial_angle: f32,
    pub fog: [f32; 3],
    pub rain: f32,
    pub strength: f32,
    pub debug_view: bool,
}

impl MakoPackGlobals {
    fn new(state: &FrameState, size: (u32, u32), frame: u32, wetness: f32) -> Self {
        let (width, height) = (size.0 as f32, size.1 as f32);
        let [r, g, b] = state.fog;
        Self {
            view: state.view.to_cols_array_2d(),
            view_inv: state.view.inverse().to_cols_array_2d(),
            proj: state.proj.to_cols_array_2d(),
            proj_inv: state.proj.inverse().to_cols_array_2d(),
            camera_pos: [
                (state.feet.x % POSITION_WRAP) as f32,
                state.feet.y as f32,
                (state.feet.z % POSITION_WRAP) as f32,
                0.0,
            ],
            render_origin: state.origin.as_vec3().extend(0.0).to_array(),
            screen_size: [width, height, 1.0 / width, 1.0 / height],
            time: [
                (state.seconds % COUNTER_WRAP) as f32,
                state.world_time.rem_euclid(DAY_TICKS) as f32,
                frame as f32,
                (state.celestial_angle + 0.25).rem_euclid(1.0),
            ],
            fog_color: [r, g, b, 1.0],
            env: [
                state.rain,
                wetness,
                state.strength,
                f32::from(u8::from(state.debug_view)),
            ],
        }
    }
}

pub(crate) fn ease_wetness(wetness: f32, rain: f32, seconds: f32) -> f32 {
    rain + (wetness - rain) * 0.5_f32.powf(seconds.max(0.0) / WETNESS_HALF_LIFE)
}

struct Layouts {
    globals: wgpu::BindGroupLayout,
    textures: wgpu::BindGroupLayout,
    pipeline: wgpu::PipelineLayout,
}

impl Layouts {
    fn new(device: &wgpu::Device) -> Self {
        let globals = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shader pack globals"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    // With a size here, a pack that declares a larger struct fails when its pipeline is
                    // built (inside the error scope) and not at every draw.
                    min_binding_size: NonZeroU64::new(GLOBALS_BYTES),
                },
                count: None,
            }],
        });
        let texture = |binding, sample_type| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let sampler = |binding, kind| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(kind),
            count: None,
        };
        let color = wgpu::TextureSampleType::Float { filterable: true };
        let textures = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shader pack textures"),
            entries: &[
                texture(0, color),
                texture(1, wgpu::TextureSampleType::Depth),
                texture(2, wgpu::TextureSampleType::Depth),
                texture(3, color),
                sampler(4, wgpu::SamplerBindingType::Filtering),
                sampler(5, wgpu::SamplerBindingType::NonFiltering),
            ],
        });
        let pipeline = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shader pack"),
            bind_group_layouts: &[Some(&globals), Some(&textures)],
            immediate_size: 0,
        });
        Self {
            globals,
            textures,
            pipeline,
        }
    }
}

struct Samplers {
    linear: wgpu::Sampler,
    nearest: wgpu::Sampler,
}

fn target(
    device: &wgpu::Device,
    label: &str,
    size: (u32, u32),
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: usage | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

fn texture_format(format: TargetFormat, scene: wgpu::TextureFormat) -> wgpu::TextureFormat {
    match format {
        TargetFormat::Scene => scene,
        TargetFormat::Rgba16Float => wgpu::TextureFormat::Rgba16Float,
        TargetFormat::Depth32Float => wgpu::TextureFormat::Depth32Float,
    }
}

struct Targets {
    size: (u32, u32),
    scene_color: wgpu::TextureView,
    ping: [wgpu::TextureView; 2],
    depth: wgpu::TextureView,
    /// What a pass reads: `ping_prev` is the scene for the first pass, then the ping target written last.
    inputs: [wgpu::BindGroup; 3],
}

impl Targets {
    fn new(
        device: &wgpu::Device,
        programs: &ProgramSet,
        scene_format: wgpu::TextureFormat,
        size: (u32, u32),
        (layouts, samplers, far_depth): (&Layouts, &Samplers, &wgpu::TextureView),
    ) -> Self {
        let specs = &programs.targets;
        let make = |spec: &mako_mods::shader_pack::TargetSpec, usage| {
            let format = texture_format(spec.format, scene_format);
            target(device, spec.name, size, format, usage)
        };
        let drawn = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let scene_color = make(&specs.scene_color, drawn);
        let ping = [make(&specs.ping, drawn), make(&specs.ping, drawn)];
        let depth = make(&specs.depth, wgpu::TextureUsages::COPY_DST);
        let input = |previous: &wgpu::TextureView| {
            let texture = |binding, view| wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::TextureView(view),
            };
            let sampler = |binding, sampler| wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::Sampler(sampler),
            };
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("shader pack textures"),
                layout: &layouts.textures,
                entries: &[
                    texture(0, &scene_color),
                    texture(1, &depth),
                    texture(2, far_depth),
                    texture(3, previous),
                    sampler(4, &samplers.linear),
                    sampler(5, &samplers.nearest),
                ],
            })
        };
        let inputs = [input(&scene_color), input(&ping[0]), input(&ping[1])];
        Self {
            size,
            scene_color,
            ping,
            depth,
            inputs,
        }
    }
}

fn build_pass(
    device: &wgpu::Device,
    layouts: &Layouts,
    vertex: &wgpu::ShaderModule,
    program: &Program,
    format: wgpu::TextureFormat,
) -> Result<wgpu::RenderPipeline, String> {
    let label = Some(program.pass.name());
    let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let fragment = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label,
        source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(&program.source)),
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label,
        layout: Some(&layouts.pipeline),
        vertex: wgpu::VertexState {
            module: vertex,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &fragment,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(format.into())],
        }),
        multiview_mask: None,
        cache: None,
    });
    let validation = pollster::block_on(validation.pop());
    let internal = pollster::block_on(internal.pop());
    match validation.or(internal) {
        Some(error) => Err(format!("{}: {error}", program.pass.name())),
        None => Ok(pipeline),
    }
}

pub(crate) struct ShaderPipeline {
    programs: Arc<ProgramSet>,
    scene_format: wgpu::TextureFormat,
    layouts: Layouts,
    samplers: Samplers,
    globals: wgpu::Buffer,
    globals_group: wgpu::BindGroup,
    composites: Vec<wgpu::RenderPipeline>,
    last: wgpu::RenderPipeline,
    /// The 1x1 stand-in for `depthtex1`, cleared to "nothing there" on first use.
    far_depth: wgpu::TextureView,
    far_ready: bool,
    targets: Targets,
    frame: u32,
    wetness: Option<(f32, f64)>,
}

impl ShaderPipeline {
    pub fn new(
        device: &wgpu::Device,
        scene_format: wgpu::TextureFormat,
        size: (u32, u32),
        programs: Arc<ProgramSet>,
    ) -> Result<Self, String> {
        let layouts = Layouts::new(device);
        let vertex = device.create_shader_module(wgpu::include_wgsl!("shader_pass.wgsl"));
        let ping_format = texture_format(programs.targets.ping.format, scene_format);
        let mut composites = Vec::new();
        let mut last = None;
        for program in &programs.programs {
            let build = |format| build_pass(device, &layouts, &vertex, program, format);
            match program.pass {
                Pass::Composite(_) => composites.push(build(ping_format)?),
                Pass::Final => last = Some(build(scene_format)?),
            }
        }
        let last = last.ok_or("the shader pack has no \"final\" pass")?;
        let sampler = |filter| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("shader pack"),
                mag_filter: filter,
                min_filter: filter,
                ..Default::default()
            })
        };
        let samplers = Samplers {
            linear: sampler(wgpu::FilterMode::Linear),
            nearest: sampler(wgpu::FilterMode::Nearest),
        };
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shader pack globals"),
            size: GLOBALS_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let globals_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shader pack globals"),
            layout: &layouts.globals,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            }],
        });
        let far_depth = target(
            device,
            "depthtex1",
            (1, 1),
            wgpu::TextureFormat::Depth32Float,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        );
        let targets = Targets::new(
            device,
            &programs,
            scene_format,
            size,
            (&layouts, &samplers, &far_depth),
        );
        Ok(Self {
            programs,
            scene_format,
            layouts,
            samplers,
            globals,
            globals_group,
            composites,
            last,
            far_depth,
            far_ready: false,
            targets,
            frame: 0,
            wetness: None,
        })
    }

    pub fn runs(&self, programs: &Arc<ProgramSet>) -> bool {
        Arc::ptr_eq(&self.programs, programs)
    }

    pub fn resize(&mut self, device: &wgpu::Device, size: (u32, u32)) {
        if self.targets.size != size {
            self.targets = Targets::new(
                device,
                &self.programs,
                self.scene_format,
                size,
                (&self.layouts, &self.samplers, &self.far_depth),
            );
        }
    }

    /// Where the world and the hand are drawn while the pack runs.
    pub fn scene_color(&self) -> &wgpu::TextureView {
        &self.targets.scene_color
    }

    pub fn prepare(&mut self, queue: &GatedQueue, state: &FrameState) {
        let wetness = self.wetness.map_or(state.rain, |(wetness, at)| {
            ease_wetness(wetness, state.rain, (state.seconds - at) as f32)
        });
        self.wetness = Some((wetness, state.seconds));
        let globals = MakoPackGlobals::new(state, self.targets.size, self.frame, wetness);
        queue.write_buffer(&self.globals, 0, bytemuck::bytes_of(&globals));
        self.frame = (self.frame + 1) % FRAME_WRAP;
    }

    /// Keeps the world's depth; must run before the hand pass clears it.
    pub fn keep_depth(&mut self, encoder: &mut wgpu::CommandEncoder, depth: &wgpu::TextureView) {
        if !self.far_ready {
            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shader pack depthtex1"),
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.far_depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            self.far_ready = true;
        }
        let (width, height) = self.targets.size;
        encoder.copy_texture_to_texture(
            depth.texture().as_image_copy(),
            self.targets.depth.texture().as_image_copy(),
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
    }

    pub fn draw(&self, encoder: &mut wgpu::CommandEncoder, output: &wgpu::TextureView) {
        let mut input = 0;
        for (n, pipeline) in self.composites.iter().enumerate() {
            let ping = n % 2;
            self.run(encoder, pipeline, input, &self.targets.ping[ping]);
            input = ping + 1;
        }
        self.run(encoder, &self.last, input, output);
    }

    fn run(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        pipeline: &wgpu::RenderPipeline,
        input: usize,
        output: &wgpu::TextureView,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("shader pack"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: output,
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
        pass.set_bind_group(0, &self.globals_group, &[]);
        pass.set_bind_group(1, &self.targets.inputs[input], &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
pub(crate) mod fixtures {
    use mako_mods::shader_pack::{NATIVE_TARGETS, NATIVE_UNIFORMS, ShaderLanguage};

    use super::*;

    pub const HEADER: &str = "
struct MakoPackGlobals {
    view: mat4x4<f32>, view_inv: mat4x4<f32>, proj: mat4x4<f32>, proj_inv: mat4x4<f32>,
    camera_pos: vec4<f32>, render_origin: vec4<f32>, screen_size: vec4<f32>,
    time: vec4<f32>, fog_color: vec4<f32>, env: vec4<f32>,
}
@group(0) @binding(0) var<uniform> globals: MakoPackGlobals;
@group(1) @binding(0) var colortex0: texture_2d<f32>;
@group(1) @binding(1) var depthtex0: texture_depth_2d;
@group(1) @binding(2) var depthtex1: texture_depth_2d;
@group(1) @binding(3) var ping_prev: texture_2d<f32>;
@group(1) @binding(4) var linear_sampler: sampler;
@group(1) @binding(5) var nearest_sampler: sampler;
";

    /// Passes the previous image on and adds nothing visible, but reads every binding.
    pub const PLAIN: &str = "
@fragment
fn fs_main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let depth = textureSample(depthtex0, nearest_sampler, uv) + textureSample(depthtex1, nearest_sampler, uv);
    let color = textureSample(ping_prev, linear_sampler, uv).rgb;
    let scene = textureSample(colortex0, linear_sampler, uv).rgb;
    return vec4<f32>(mix(scene, color, globals.env.z), 1.0) + vec4<f32>(depth * 0.0);
}";

    pub fn set(programs: &[(Pass, &str)]) -> Arc<ProgramSet> {
        Arc::new(ProgramSet {
            name: "test".into(),
            version: "1".into(),
            language: ShaderLanguage::Wgsl,
            programs: programs
                .iter()
                .map(|(pass, body)| Program {
                    pass: *pass,
                    source: format!("{HEADER}{body}"),
                })
                .collect(),
            targets: NATIVE_TARGETS,
            uniforms: NATIVE_UNIFORMS,
            glsl: None,
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::mem::offset_of;

    use mako_mods::shader_pack::NATIVE_UNIFORMS;

    use super::fixtures::{PLAIN, set};
    use super::*;

    const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

    fn noop_device() -> wgpu::Device {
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
        pollster::block_on(adapter.request_device(&Default::default()))
            .unwrap()
            .0
    }

    fn state() -> FrameState {
        FrameState {
            view: Mat4::from_rotation_y(0.4),
            proj: Mat4::perspective_rh(1.2, 1.5, 0.05, 1000.0),
            feet: DVec3::new(1_000_025.5, 64.0, -1_000_026.0),
            origin: IVec3::new(1_000_025, 65, -1_000_026),
            seconds: 3601.5,
            world_time: 30_000.0,
            celestial_angle: 0.9,
            fog: [0.1, 0.2, 0.3],
            rain: 0.5,
            strength: 0.75,
            debug_view: true,
        }
    }

    #[test]
    fn the_globals_match_the_layout_packs_are_told() {
        assert_eq!(size_of::<MakoPackGlobals>(), NATIVE_UNIFORMS.size);
        let offsets = [
            ("view", offset_of!(MakoPackGlobals, view)),
            ("view_inv", offset_of!(MakoPackGlobals, view_inv)),
            ("proj", offset_of!(MakoPackGlobals, proj)),
            ("proj_inv", offset_of!(MakoPackGlobals, proj_inv)),
            ("camera_pos", offset_of!(MakoPackGlobals, camera_pos)),
            ("render_origin", offset_of!(MakoPackGlobals, render_origin)),
            ("screen_size", offset_of!(MakoPackGlobals, screen_size)),
            ("time", offset_of!(MakoPackGlobals, time)),
            ("fog_color", offset_of!(MakoPackGlobals, fog_color)),
            ("env", offset_of!(MakoPackGlobals, env)),
        ];
        let told: Vec<_> = NATIVE_UNIFORMS
            .fields
            .iter()
            .map(|field| (field.name, field.offset))
            .collect();
        assert_eq!(told, offsets);
    }

    #[test]
    fn the_globals_wrap_positions_and_times() {
        let globals = MakoPackGlobals::new(&state(), (640, 480), 7, 0.25);
        assert_eq!(globals.camera_pos, [1.5, 64.0, -2.0, 0.0]);
        assert_eq!(
            globals.screen_size,
            [640.0, 480.0, 1.0 / 640.0, 1.0 / 480.0]
        );
        assert_eq!(globals.time[..3], [1.5, 6000.0, 7.0]);
        assert!((globals.time[3] - 0.15).abs() < 1e-6);
        assert_eq!(globals.fog_color, [0.1, 0.2, 0.3, 1.0]);
        assert_eq!(globals.env, [0.5, 0.25, 0.75, 1.0]);
        let round =
            Mat4::from_cols_array_2d(&globals.view) * Mat4::from_cols_array_2d(&globals.view_inv);
        assert!(round.abs_diff_eq(Mat4::IDENTITY, 1e-5));
    }

    #[test]
    fn wetness_follows_the_rain_slowly() {
        assert_eq!(ease_wetness(0.0, 1.0, 0.0), 0.0);
        assert!((ease_wetness(0.0, 1.0, WETNESS_HALF_LIFE) - 0.5).abs() < 1e-6);
        assert!((ease_wetness(1.0, 0.0, WETNESS_HALF_LIFE) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn broken_packs_are_errors_and_the_device_stays_usable() {
        let device = noop_device();
        let build = |programs| ShaderPipeline::new(&device, FORMAT, (8, 8), programs);
        let body = |code: &str| {
            format!(
                "@fragment fn fs_main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {{ {code} }}"
            )
        };
        let larger = "@group(0) @binding(0) var<uniform> more: array<vec4<f32>, 64>;
@fragment fn fs_main() -> @location(0) vec4<f32> { return more[63]; }";
        let unknown = body("return textureLoad(missing, vec2<i32>(0), 0);");
        let unbound = format!(
            "@group(2) @binding(0) var other: texture_2d<f32>;\n{}",
            body("return textureLoad(other, vec2<i32>(0), 0);")
        );
        for source in ["fn fs_main(", "", larger, &unknown, &unbound] {
            let error = build(set(&[(Pass::Composite(0), source), (Pass::Final, PLAIN)]))
                .err()
                .unwrap_or_else(|| panic!("built: {source}"));
            assert!(error.starts_with("composite: "), "{error}");
        }
        assert!(build(set(&[(Pass::Composite(0), PLAIN)])).is_err());
        assert!(build(set(&[(Pass::Final, PLAIN)])).is_ok());
    }
}
