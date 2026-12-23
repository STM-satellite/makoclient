use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use mako_assets::Image;

use crate::daylight::WeatherView;
use crate::deferred::Deferred;
use crate::queue_gate::GatedQueue;
use crate::sky::{body_texture, valid_image};

pub const MAX_RADIUS: i32 = 20;
pub const MAX_COLUMNS: usize = ((MAX_RADIUS * 2 + 1) * (MAX_RADIUS * 2 + 1)) as usize;
pub const MAX_BOLTS: usize = 4;
pub const RAIN_RATE: f32 = 0.2;
pub const BOLT_LIFE: f32 = 0.35;
const BOLT_NODES: usize = 8;
const BOLT_STEP: f32 = 16.0;
const BOLT_WANDER: u32 = 5;
const BOLT_BRANCHES: usize = 2;
const BRANCH_NODES: usize = 3;
const BRANCH_WANDER: u32 = 15;
const BOLT_LAYERS: usize = 4;
const BOLT_LAYER_ALPHA: f32 = 0.3;
const BOLT_SEGMENTS: usize = BOLT_NODES + BOLT_BRANCHES * BRANCH_NODES;
const BOLT_VERTICES_PER_SEGMENT: usize = 24;
const BOLT_VERTICES: usize = BOLT_SEGMENTS * BOLT_VERTICES_PER_SEGMENT * BOLT_LAYERS;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RainColumn {
    pub x: i32,
    pub z: i32,
    pub top: i32,
    pub snow: bool,
    pub sky: u8,
    pub block: u8,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
struct StreakInstance {
    column: [f32; 3],
    meta: u32,
}

pub fn pack_meta(snow: bool, sky: u8, block: u8) -> u32 {
    u32::from(snow) | u32::from(sky.min(15)) << 8 | u32::from(block.min(15)) << 16
}

fn instance(column: &RainColumn) -> StreakInstance {
    StreakInstance {
        column: [column.x as f32, column.top as f32, column.z as f32],
        meta: pack_meta(column.snow, column.sky, column.block),
    }
}

const STREAK_ATTRIBUTES: [wgpu::VertexAttribute; 2] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Uint32];
/// What the pipelines for rain and snow take: six vertices for each instance.
pub(crate) const STREAK_INSTANCES: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: std::mem::size_of::<StreakInstance>() as u64,
    step_mode: wgpu::VertexStepMode::Instance,
    attributes: &STREAK_ATTRIBUTES,
};
const BOLT_ATTRIBUTES: [wgpu::VertexAttribute; 2] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bolt {
    pub pos: [f32; 3],
    pub age: f32,
    pub seed: u64,
}

pub fn bolt_intensity(age: f32) -> f32 {
    if !(0.0..BOLT_LIFE).contains(&age) {
        return 0.0;
    }
    let fade = 1.0 - age / BOLT_LIFE;
    if (age * 20.0) as u32 % 2 == 1 {
        fade * 0.5
    } else {
        fade
    }
}

#[derive(Debug, Clone, Default)]
pub struct WeatherState {
    raining: bool,
    held: bool,
    rain: f32,
    thunder: f32,
    time: f32,
    bolts: Vec<Bolt>,
    next_seed: u64,
    dirty: bool,
}

impl WeatherState {
    pub fn set_raining(&mut self, raining: bool) {
        self.raining = raining;
        self.held = false;
        self.rain = if raining { 0.0 } else { 1.0 };
    }

    pub fn apply_server_game_state(&mut self, reason: u8, value: f32) {
        match reason {
            1 => self.rain = 0.0,
            2 => self.rain = 1.0,
            7 => self.set_rain_strength(value),
            8 => self.set_thunder_strength(value),
            _ => return,
        }
        self.held = true;
    }

    pub fn set_rain_strength(&mut self, value: f32) {
        self.rain = if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }

    pub fn set_thunder_strength(&mut self, value: f32) {
        self.thunder = if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }

    pub fn apply_game_state(&mut self, reason: u8, value: f32) {
        match reason {
            1 => self.set_raining(true),
            2 => self.set_raining(false),
            7 => self.set_rain_strength(value),
            8 => self.set_thunder_strength(value),
            _ => {}
        }
    }

    pub fn strike(&mut self, pos: [f32; 3]) {
        self.next_seed = self
            .next_seed
            .wrapping_add(0x9E37_79B9_7F4A_7C15)
            .wrapping_add(u64::from(pos[0].to_bits()) << 32 | u64::from(pos[2].to_bits()));
        if self.bolts.len() == MAX_BOLTS {
            self.bolts.remove(0);
        }
        self.bolts.push(Bolt {
            pos,
            age: 0.0,
            seed: self.next_seed,
        });
        self.dirty = true;
    }

    pub fn advance(&mut self, seconds: f32) {
        let seconds = seconds.clamp(0.0, 1.0);
        self.time = (self.time + seconds) % 4096.0;
        if !self.held {
            let step = RAIN_RATE * seconds;
            self.rain = if self.raining {
                (self.rain + step).min(1.0)
            } else {
                (self.rain - step).max(0.0)
            };
        }
        let before = self.bolts.len();
        for bolt in &mut self.bolts {
            bolt.age += seconds;
        }
        self.bolts.retain(|bolt| bolt.age < BOLT_LIFE);
        if self.bolts.len() != before {
            self.dirty = true;
        }
    }

    pub fn flash(&self) -> f32 {
        self.bolts
            .iter()
            .map(|bolt| bolt_intensity(bolt.age))
            .fold(0.0, f32::max)
    }

    pub fn view(&self) -> WeatherView {
        WeatherView {
            rain: self.rain,
            thunder: self.thunder,
            flash: self.flash(),
            time: self.time,
        }
    }

    pub fn view_combined(&self) -> WeatherView {
        WeatherView {
            thunder: self.thunder * self.rain,
            ..self.view()
        }
    }

    pub fn bolts(&self) -> &[Bolt] {
        &self.bolts
    }

    pub fn take_bolts_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    pub fn clear(&mut self) {
        *self = Self::default();
        self.dirty = true;
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct BoltVertex {
    pos: [f32; 3],
    alpha: f32,
}

struct Lcg(u64);

impl Lcg {
    fn below(&mut self, bound: u32) -> i32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) % u64::from(bound)) as i32
    }

    fn step(&mut self, wander: u32) -> f32 {
        (self.below(wander * 2 + 1) - wander as i32) as f32
    }
}

fn tube(out: &mut Vec<BoltVertex>, a: Vec3, b: Vec3, half_a: f32, half_b: f32) {
    let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
    let v = |p: Vec3| BoltVertex {
        pos: p.to_array(),
        alpha: BOLT_LAYER_ALPHA,
    };
    for side in 0..4 {
        let (x0, z0) = corners[side];
        let (x1, z1) = corners[(side + 1) % 4];
        let a0 = a + Vec3::new(x0 * half_a, 0.0, z0 * half_a);
        let a1 = a + Vec3::new(x1 * half_a, 0.0, z1 * half_a);
        let b0 = b + Vec3::new(x0 * half_b, 0.0, z0 * half_b);
        let b1 = b + Vec3::new(x1 * half_b, 0.0, z1 * half_b);
        out.extend_from_slice(&[v(a0), v(a1), v(b1), v(a0), v(b1), v(b0)]);
    }
}

pub fn bolt_vertices(bolt: &Bolt, out: &mut Vec<BoltVertex>) {
    let mut rng = Lcg(bolt.seed);
    let ground = Vec3::from(bolt.pos);
    let mut main = [ground; BOLT_NODES + 1];
    let (mut dx, mut dz) = (0.0, 0.0);
    for (i, node) in main.iter_mut().enumerate().skip(1) {
        dx += rng.step(BOLT_WANDER);
        dz += rng.step(BOLT_WANDER);
        *node = ground + Vec3::new(dx, i as f32 * BOLT_STEP, dz);
    }
    let mut branches = [[ground; BRANCH_NODES + 1]; BOLT_BRANCHES];
    for branch in &mut branches {
        let start = BRANCH_NODES + rng.below((BOLT_NODES - BRANCH_NODES) as u32) as usize;
        let origin = main[start];
        let (mut bx, mut bz) = (0.0, 0.0);
        for (i, node) in branch.iter_mut().enumerate() {
            if i > 0 {
                bx += rng.step(BRANCH_WANDER);
                bz += rng.step(BRANCH_WANDER);
            }
            *node = origin + Vec3::new(bx, -(i as f32) * BOLT_STEP, bz);
        }
    }
    for layer in 0..BOLT_LAYERS {
        let half = 0.1 + layer as f32 * 0.2;
        for (i, pair) in main.windows(2).enumerate() {
            let widen = |n: usize| half * (n as f32 * 0.1 + 1.0);
            tube(out, pair[0], pair[1], widen(i), widen(i + 1));
        }
        for branch in &branches {
            for pair in branch.windows(2) {
                tube(out, pair[0], pair[1], half, half);
            }
        }
    }
}
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct WeatherUniform {
    view_proj: [[f32; 4]; 4],
    eye: [f32; 4],
    params: [f32; 4],
    origin: [f32; 4],
}

struct Pipelines {
    streaks: wgpu::RenderPipeline,
    bolts: wgpu::RenderPipeline,
}

pub struct WeatherRenderer {
    device: wgpu::Device,
    queue: GatedQueue,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    instances: wgpu::Buffer,
    bolt_buffer: wgpu::Buffer,
    group: Option<wgpu::BindGroup>,
    /// Rain and snow.
    views: Option<[wgpu::TextureView; 2]>,
    pipelines: Deferred<Pipelines>,
    scratch: Vec<StreakInstance>,
    bolt_scratch: Vec<BoltVertex>,
    column_count: u32,
    /// Whether there are columns with rain and with snow.
    kinds: [bool; 2],
    bolt_count: u32,
    radius: f32,
    draw_rain: bool,
    draw_bolts: bool,
}

impl WeatherRenderer {
    pub fn new(
        device: &wgpu::Device,
        queue: &GatedQueue,
        color_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
    ) -> Self {
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("weather uniform"),
            size: std::mem::size_of::<WeatherUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let instances = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rain columns"),
            size: (MAX_COLUMNS * std::mem::size_of::<StreakInstance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bolt_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lightning"),
            size: (MAX_BOLTS * BOLT_VERTICES * std::mem::size_of::<BoltVertex>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("weather"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let texture_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("weather"),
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
                texture_entry(1),
                texture_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("weather"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipelines = {
            let device = device.clone();
            Deferred::after_first_frame(move || {
                let shader = device.create_shader_module(wgpu::include_wgsl!("weather.wgsl"));
                let make = |label, vertex, fragment, buffer, blend| {
                    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                        label: Some(label),
                        layout: Some(&pipeline_layout),
                        vertex: wgpu::VertexState {
                            module: &shader,
                            entry_point: Some(vertex),
                            compilation_options: Default::default(),
                            buffers: &[Some(buffer)],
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
                            entry_point: Some(fragment),
                            compilation_options: Default::default(),
                            targets: &[Some(wgpu::ColorTargetState {
                                format: color_format,
                                blend: Some(blend),
                                write_mask: wgpu::ColorWrites::ALL,
                            })],
                        }),
                        multiview_mask: None,
                        cache: None,
                    })
                };
                let additive = wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::SrcAlpha,
                        dst_factor: wgpu::BlendFactor::One,
                        operation: wgpu::BlendOperation::Add,
                    },
                    alpha: wgpu::BlendComponent::OVER,
                };
                let streaks = make(
                    "rain streaks",
                    "vs_streak",
                    "fs_streak",
                    STREAK_INSTANCES,
                    wgpu::BlendState::ALPHA_BLENDING,
                );
                let bolts = make(
                    "lightning",
                    "vs_bolt",
                    "fs_bolt",
                    wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<BoltVertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &BOLT_ATTRIBUTES,
                    },
                    additive,
                );
                Pipelines { streaks, bolts }
            })
        };
        Self {
            device: device.clone(),
            queue: queue.clone(),
            layout,
            sampler,
            uniform,
            instances,
            bolt_buffer,
            group: None,
            views: None,
            pipelines,
            scratch: Vec::with_capacity(MAX_COLUMNS),
            bolt_scratch: Vec::with_capacity(BOLT_VERTICES),
            column_count: 0,
            kinds: [false; 2],
            bolt_count: 0,
            radius: 10.0,
            draw_rain: false,
            draw_bolts: false,
        }
    }

    pub fn set_textures(&mut self, rain: &Image, snow: &Image) -> bool {
        if !valid_image(rain, 1, 1) || !valid_image(snow, 1, 1) {
            return false;
        }
        let rain_view = body_texture(&self.device, &self.queue, "rain", rain);
        let snow_view = body_texture(&self.device, &self.queue, "snow", snow);
        self.group = Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("weather"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&rain_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&snow_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        }));
        self.views = Some([rain_view, snow_view]);
        true
    }

    pub fn set_columns(&mut self, columns: &[RainColumn], radius: i32) {
        self.scratch.clear();
        self.scratch
            .extend(columns.iter().take(MAX_COLUMNS).map(instance));
        self.column_count = self.scratch.len() as u32;
        self.kinds = [false, true].map(|snow| {
            let mut drawn = columns.iter().take(MAX_COLUMNS);
            drawn.any(|column| column.snow == snow)
        });
        self.radius = radius.clamp(1, MAX_RADIUS) as f32;
        if !self.scratch.is_empty() {
            self.queue
                .write_buffer(&self.instances, 0, bytemuck::cast_slice(&self.scratch));
        }
    }

    pub fn set_bolts(&mut self, bolts: &[Bolt]) {
        self.bolt_scratch.clear();
        for bolt in bolts.iter().take(MAX_BOLTS) {
            bolt_vertices(bolt, &mut self.bolt_scratch);
        }
        self.bolt_count = self.bolt_scratch.len() as u32;
        if !self.bolt_scratch.is_empty() {
            self.queue.write_buffer(
                &self.bolt_buffer,
                0,
                bytemuck::cast_slice(&self.bolt_scratch),
            );
        }
    }

    pub fn prepare(
        &mut self,
        view_proj: &Mat4,
        (eye, origin): (Vec3, Vec3),
        weather: WeatherView,
        sun: f32,
        active: bool,
    ) {
        let bolt_alpha = weather.flash;
        self.draw_rain =
            active && self.group.is_some() && weather.rain > 0.0 && self.column_count > 0;
        self.draw_bolts = active && self.group.is_some() && bolt_alpha > 0.0 && self.bolt_count > 0;
        if !self.draw_rain && !self.draw_bolts {
            return;
        }
        let uniform = WeatherUniform {
            view_proj: view_proj.to_cols_array_2d(),
            eye: [eye.x, eye.y, eye.z, weather.time],
            params: [weather.rain, self.radius, sun, bolt_alpha],
            origin: origin.extend(0.0).to_array(),
        };
        self.queue
            .write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
    }

    pub(crate) fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    /// The textures of rain and snow.
    pub(crate) fn views(&self) -> Option<&[wgpu::TextureView; 2]> {
        self.views.as_ref()
    }

    /// Whether there is any rain or snow this frame.
    pub(crate) fn has_streaks(&self) -> bool {
        self.draw_rain
    }

    pub(crate) fn has_bolts(&self) -> bool {
        self.draw_bolts
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_streaks(pass);
        self.draw_lightning(pass);
    }

    /// The rain and the snow.
    pub(crate) fn draw_streaks(&self, pass: &mut wgpu::RenderPass<'_>) {
        let Some(group) = &self.group else {
            return;
        };
        if self.draw_rain {
            pass.set_pipeline(&self.pipelines.streaks);
            pass.set_bind_group(0, group, &[]);
            pass.set_vertex_buffer(0, self.instances.slice(..));
            pass.draw(0..6, 0..self.column_count);
        }
    }

    /// Draws only the rain or only the snow with the pipeline of a shader pack for it, which has the weather's own
    /// bind group at `group`.
    pub(crate) fn draw_pack(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        snow: bool,
        pipeline: &wgpu::RenderPipeline,
        group: u32,
    ) {
        let (Some(own), true) = (&self.group, self.draw_rain) else {
            return;
        };
        if self.kinds[usize::from(snow)] {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(group, own, &[]);
            pass.set_vertex_buffer(0, self.instances.slice(..));
            pass.draw(0..6, 0..self.column_count);
        }
    }

    pub(crate) fn draw_lightning(&self, pass: &mut wgpu::RenderPass<'_>) {
        let Some(group) = &self.group else {
            return;
        };
        if self.draw_bolts {
            pass.set_pipeline(&self.pipelines.bolts);
            pass.set_bind_group(0, group, &[]);
            pass.set_vertex_buffer(0, self.bolt_buffer.slice(..));
            pass.draw(0..self.bolt_count, 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn begin_raining_eases_up_over_five_seconds() {
        let mut state = WeatherState::default();
        state.set_raining(true);
        assert_eq!(state.view().rain, 0.0);
        state.advance(1.0);
        assert!(close(state.view().rain, 0.2));
        for _ in 0..10 {
            state.advance(1.0);
        }
        assert_eq!(state.view().rain, 1.0);
    }

    #[test]
    fn end_raining_eases_down_from_full() {
        let mut state = WeatherState::default();
        state.set_raining(false);
        assert_eq!(state.view().rain, 1.0);
        state.advance(0.5);
        assert!(close(state.view().rain, 0.9));
        for _ in 0..10 {
            state.advance(1.0);
        }
        assert_eq!(state.view().rain, 0.0);
    }

    #[test]
    fn one_tick_moves_the_strength_by_one_hundredth() {
        let mut state = WeatherState::default();
        state.set_raining(true);
        state.advance(0.05);
        assert!(close(state.view().rain, 0.01));
    }

    #[test]
    fn strength_packets_set_the_values_and_clamp() {
        let mut state = WeatherState::default();
        state.set_rain_strength(0.4);
        state.set_thunder_strength(0.75);
        let view = state.view();
        assert!(close(view.rain, 0.4) && close(view.thunder, 0.75));
        state.set_rain_strength(5.0);
        state.set_thunder_strength(f32::NAN);
        let view = state.view();
        assert_eq!((view.rain, view.thunder), (1.0, 0.0));
    }

    #[test]
    fn game_state_reasons_map_to_weather() {
        let mut state = WeatherState::default();
        state.apply_game_state(1, 0.0);
        assert_eq!(state.view().rain, 0.0);
        state.apply_game_state(7, 0.6);
        assert!(close(state.view().rain, 0.6));
        state.apply_game_state(8, 0.9);
        assert!(close(state.view().thunder, 0.9));
        state.apply_game_state(2, 0.0);
        assert_eq!(state.view().rain, 1.0);
        state.apply_game_state(3, 1.0);
        assert_eq!(state.view().rain, 1.0);
        for _ in 0..10 {
            state.advance(1.0);
        }
        assert_eq!(state.view().rain, 0.0);
    }

    #[test]
    fn server_packets_hold_their_values_between_packets() {
        let mut state = WeatherState::default();
        state.apply_server_game_state(1, 0.0);
        state.advance(1.0);
        assert_eq!(state.view().rain, 0.0);
        state.apply_server_game_state(7, 0.5);
        state.advance(1.0);
        assert!(close(state.view().rain, 0.5));
        state.apply_server_game_state(2, 0.0);
        state.advance(10.0);
        assert_eq!(state.view().rain, 1.0);
        state.apply_server_game_state(7, 0.0);
        state.advance(10.0);
        assert_eq!(state.view().rain, 0.0);
    }

    #[test]
    fn thunder_counts_only_as_strong_as_the_rain() {
        let mut state = WeatherState::default();
        state.apply_server_game_state(8, 1.0);
        assert_eq!(state.view_combined().thunder, 0.0);
        state.apply_server_game_state(7, 0.5);
        assert!(close(state.view_combined().thunder, 0.5));
        assert!(close(state.view().thunder, 1.0));
    }

    #[test]
    fn a_strike_flashes_and_then_expires() {
        let mut state = WeatherState::default();
        assert!(state.view().is_calm());
        state.strike([1.0, 64.0, 2.0]);
        assert!(state.take_bolts_dirty());
        assert!(!state.take_bolts_dirty());
        assert_eq!(state.view().flash, 1.0);
        assert_eq!(state.bolts().len(), 1);
        state.advance(0.1);
        let flash = state.view().flash;
        assert!(flash > 0.0 && flash < 1.0);
        state.advance(BOLT_LIFE);
        assert!(state.bolts().is_empty());
        assert_eq!(state.view().flash, 0.0);
        assert!(state.take_bolts_dirty());
    }

    #[test]
    fn only_the_newest_bolts_are_kept() {
        let mut state = WeatherState::default();
        for i in 0..6 {
            state.strike([i as f32, 64.0, 0.0]);
        }
        assert_eq!(state.bolts().len(), MAX_BOLTS);
        assert_eq!(state.bolts()[0].pos[0], 2.0);
        assert_ne!(state.bolts()[0].seed, state.bolts()[1].seed);
    }

    #[test]
    fn bolt_intensity_fades_and_flickers() {
        assert_eq!(bolt_intensity(0.0), 1.0);
        assert!(bolt_intensity(0.06) < bolt_intensity(0.04));
        assert_eq!(bolt_intensity(BOLT_LIFE), 0.0);
        assert_eq!(bolt_intensity(-1.0), 0.0);
    }

    #[test]
    fn clear_resets_everything() {
        let mut state = WeatherState::default();
        state.set_raining(true);
        state.set_rain_strength(0.5);
        state.set_thunder_strength(1.0);
        state.strike([0.0; 3]);
        state.clear();
        assert!(state.view().is_calm());
        assert!(state.bolts().is_empty());
    }

    #[test]
    fn bolts_are_deterministic_jagged_and_touch_the_ground() {
        let bolt = Bolt {
            pos: [10.0, 64.0, -5.0],
            age: 0.0,
            seed: 42,
        };
        let mut a = Vec::new();
        let mut b = Vec::new();
        bolt_vertices(&bolt, &mut a);
        bolt_vertices(&bolt, &mut b);
        assert_eq!(a, b);
        assert_eq!(a.len(), BOLT_VERTICES);
        let min = a.iter().map(|v| v.pos[1]).fold(f32::MAX, f32::min);
        let max = a.iter().map(|v| v.pos[1]).fold(f32::MIN, f32::max);
        assert!(close(min, 64.0) && close(max, 64.0 + BOLT_NODES as f32 * BOLT_STEP));
        let spread = a.iter().map(|v| v.pos[0]).fold(f32::MIN, f32::max)
            - a.iter().map(|v| v.pos[0]).fold(f32::MAX, f32::min);
        assert!(spread > 2.0);
        assert!(a.iter().all(|v| v.alpha > 0.0 && v.alpha <= 1.0));
        let other = Bolt { seed: 43, ..bolt };
        let mut c = Vec::new();
        bolt_vertices(&other, &mut c);
        assert_ne!(a, c);
    }

    #[test]
    fn meta_packs_snow_and_light() {
        assert_eq!(pack_meta(false, 0, 0), 0);
        assert_eq!(pack_meta(true, 15, 7), 1 | 15 << 8 | 7 << 16);
        assert_eq!(pack_meta(false, 200, 200), 15 << 8 | 15 << 16);
    }

    #[test]
    fn instances_use_world_coordinates() {
        let column = RainColumn {
            x: -3,
            z: 9,
            top: 70,
            snow: true,
            sky: 15,
            block: 0,
        };
        let packed = instance(&column);
        assert_eq!(packed.column, [-3.0, 70.0, 9.0]);
        assert_eq!(packed.meta & 1, 1);
        assert_eq!(MAX_COLUMNS, 1681);
    }
}
