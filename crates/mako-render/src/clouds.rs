use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use mako_assets::Image;

use crate::daylight::{Dimension, Environment, brightness, horizon_glow};
use crate::deferred::Deferred;
use crate::frame_uniforms::{FrameUniforms, Slot};
use crate::queue_gate::GatedQueue;

pub const GRID: usize = 256;
pub const CELL: f32 = 12.0;
pub const FAST_CELL: f32 = 8.0;
pub const MIN_CHUNKS: f32 = 4.0;
pub const Z_SHIFT_CELLS: f32 = 0.33;
pub const HEIGHT: f64 = 128.0;
pub const LAYER_OFFSET: f64 = 0.33;
pub const THICKNESS: f32 = 4.0;
pub const DRIFT_PER_TICK: f64 = 0.03;
pub const ALPHA: f32 = 0.8;

const SHADE_TOP: f32 = 1.0;
const SHADE_BOTTOM: f32 = 0.7;
const SHADE_X: f32 = 0.9;
const SHADE_Z: f32 = 0.8;
const MASK_THRESHOLD: u8 = 128;
const GLOW_TINT: f32 = 0.35;
const RAIN_GREY: f32 = 0.6;
const THUNDER_GREY: f32 = 0.35;
const INITIAL_VERTICES: usize = 4096;
const NEAR_MARGIN: f32 = 0.1;

/// A cloud layer other than the 1.8.9 one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CloudLayer {
    /// Height of the underside of the clouds.
    pub height: f64,
    /// How far from the eye clouds are drawn; they fade out towards it.
    pub reach: f32,
}

/// The 1.21.11 layer. The height (and the 0.8 alpha) are the overworld's `cloud_height` and
/// `cloud_color` in the game's `dimension_type/overworld.json`. The fade ends where the real
/// client's frames put it: linear in the straight-line distance from the eye.
pub const MODERN_LAYER: CloudLayer = CloudLayer {
    height: 192.33,
    reach: 1024.0,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CloudSettings {
    pub enabled: bool,
    pub fancy: bool,
}

impl Default for CloudSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            fancy: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Weather {
    pub rain: f32,
    pub thunder: f32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, PartialEq)]
pub struct CloudVertex {
    pub pos: [f32; 3],
    pub shade: f32,
}

const VERTEX_SIZE: u64 = std::mem::size_of::<CloudVertex>() as u64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudMask {
    cells: Vec<bool>,
}

impl CloudMask {
    pub fn from_image(image: &Image) -> Option<Self> {
        if image.width as usize != GRID
            || image.height as usize != GRID
            || image.rgba.len() != GRID * GRID * 4
        {
            return None;
        }
        let cells = image
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|px| px[3] >= MASK_THRESHOLD)
            .collect();
        Some(Self { cells })
    }

    pub fn get(&self, x: i64, z: i64) -> bool {
        let x = x.rem_euclid(GRID as i64) as usize;
        let z = z.rem_euclid(GRID as i64) as usize;
        self.cells[z * GRID + x]
    }
}

pub fn drift(ticks: f64) -> f64 {
    ticks * DRIFT_PER_TICK
}

pub fn cell_size(wide: bool) -> f32 {
    if wide { CELL } else { FAST_CELL }
}

pub fn z_shift(wide: bool) -> f64 {
    if wide {
        f64::from(CELL * Z_SHIFT_CELLS)
    } else {
        0.0
    }
}

pub fn center_cell(camera: f64, drift: f64, cell: f32) -> i64 {
    ((camera - drift) / f64::from(cell)).floor() as i64
}

pub fn cell_radius(far: f32, cell: f32) -> i32 {
    (far / cell).ceil() as i32 + 1
}

pub fn shown_at(far: f32) -> bool {
    far >= MIN_CHUNKS * 16.0
}

pub fn cloud_color(angle: f32, weather: Weather) -> [f32; 3] {
    let f = brightness(angle);
    let mut c = [f * 0.9 + 0.1, f * 0.9 + 0.1, f * 0.85 + 0.15];
    if let Some(glow) = horizon_glow(angle) {
        let k = GLOW_TINT * glow.alpha;
        for (value, tint) in c.iter_mut().zip(glow.color) {
            *value += (*value * tint - *value) * k;
        }
    }
    let rain = weather.rain.clamp(0.0, 1.0);
    let thunder = weather.thunder.clamp(0.0, 1.0);
    let grey = c[0] * 0.3 + c[1] * 0.59 + c[2] * 0.11;
    let rain_grey = grey * RAIN_GREY;
    let thunder_grey = grey * THUNDER_GREY;
    c.map(|value| {
        let wet = value + (rain_grey - value) * rain;
        wet + (thunder_grey - wet) * thunder
    })
}

fn push_quad(out: &mut Vec<CloudVertex>, p: [[f32; 3]; 4], shade: f32) {
    let v = |i: usize| CloudVertex { pos: p[i], shade };
    out.extend_from_slice(&[v(0), v(1), v(2), v(0), v(2), v(3)]);
}

fn flipped([a, b, c, d]: [[f32; 3]; 4]) -> [[f32; 3]; 4] {
    [a, d, c, b]
}

fn runs(
    range: std::ops::Range<i32>,
    mut keep: impl FnMut(i32) -> bool,
    mut emit: impl FnMut(i32, i32),
) {
    let mut i = range.start;
    while i < range.end {
        if keep(i) {
            let start = i;
            while i < range.end && keep(i) {
                i += 1;
            }
            emit(start, i);
        } else {
            i += 1;
        }
    }
}

pub fn build_mesh(
    mask: &CloudMask,
    center: (i64, i64),
    radius: i32,
    cell: f32,
    fancy: bool,
    out: &mut Vec<CloudVertex>,
) {
    out.clear();
    let filled = |i: i32, j: i32| mask.get(center.0 + i64::from(i), center.1 + i64::from(j));
    let top = if fancy { THICKNESS } else { 0.0 };
    let span = -radius..radius + 1;
    for j in span.clone() {
        let z0 = j as f32 * cell;
        let z1 = z0 + cell;
        runs(
            span.clone(),
            |i| filled(i, j),
            |a, b| {
                let x0 = a as f32 * cell;
                let x1 = b as f32 * cell;
                let quad = [[x0, top, z0], [x1, top, z0], [x1, top, z1], [x0, top, z1]];
                push_quad(out, if fancy { flipped(quad) } else { quad }, SHADE_TOP);
                if !fancy {
                    return;
                }
                push_quad(
                    out,
                    [[x0, 0.0, z0], [x1, 0.0, z0], [x1, 0.0, z1], [x0, 0.0, z1]],
                    SHADE_BOTTOM,
                );
                for (x, open, outward) in
                    [(x0, !filled(a - 1, j), false), (x1, !filled(b, j), true)]
                {
                    if open {
                        let quad = [[x, 0.0, z0], [x, top, z0], [x, top, z1], [x, 0.0, z1]];
                        push_quad(out, if outward { quad } else { flipped(quad) }, SHADE_X);
                    }
                }
            },
        );
        if !fancy {
            continue;
        }
        for (z, dj) in [(z0, -1), (z1, 1)] {
            runs(
                span.clone(),
                |i| filled(i, j) && !filled(i, j + dj),
                |a, b| {
                    let x0 = a as f32 * cell;
                    let x1 = b as f32 * cell;
                    let quad = [[x0, 0.0, z], [x1, 0.0, z], [x1, top, z], [x0, top, z]];
                    push_quad(out, if dj > 0 { quad } else { flipped(quad) }, SHADE_Z);
                },
            );
        }
    }
}

pub fn eye_inside_cloud(mask: &CloudMask, center: (i64, i64), eye: Vec3, fancy: bool) -> bool {
    let cell = cell_size(fancy);
    let top = if fancy { THICKNESS } else { 0.0 };
    if eye.y < -NEAR_MARGIN || eye.y > top + NEAR_MARGIN {
        return false;
    }
    let cell = |v: f32| (v / cell).floor() as i64;
    let xs = [cell(eye.x - NEAR_MARGIN), cell(eye.x + NEAR_MARGIN)];
    let zs = [cell(eye.z - NEAR_MARGIN), cell(eye.z + NEAR_MARGIN)];
    xs.iter()
        .any(|&i| zs.iter().any(|&j| mask.get(center.0 + i, center.1 + j)))
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct CloudUniform {
    view_proj: [[f32; 4]; 4],
    color: [f32; 4],
    fog: [f32; 4],
    offset: [f32; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MeshKey {
    center: (i64, i64),
    radius: i32,
    wide: bool,
    fancy: bool,
}

/// How a shader pack draws the clouds. Its own bind groups have to be set already.
pub(crate) struct PackClouds<'a> {
    /// Only depth, then color; without and with culling.
    pub pipelines: &'a [[wgpu::RenderPipeline; 2]; 2],
    /// Where the pipelines have the clouds' own bind group.
    pub group: u32,
}

/// The vertices the cloud pipelines take.
pub(crate) const CLOUD_VERTICES: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: VERTEX_SIZE,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32],
};

struct Pipelines {
    depth: wgpu::RenderPipeline,
    color: wgpu::RenderPipeline,
    culled_depth: wgpu::RenderPipeline,
    culled_color: wgpu::RenderPipeline,
}

pub struct CloudRenderer {
    device: wgpu::Device,
    queue: GatedQueue,
    layout: wgpu::BindGroupLayout,
    group: wgpu::BindGroup,
    vertices: wgpu::Buffer,
    capacity: usize,
    scratch: Vec<CloudVertex>,
    built: Option<MeshKey>,
    vertex_count: u32,
    mask: Option<CloudMask>,
    pipelines: Deferred<Pipelines>,
    active: bool,
    fancy: bool,
    cull: bool,
    layer: Option<CloudLayer>,
}

impl CloudRenderer {
    pub fn new(
        device: &wgpu::Device,
        queue: &GatedQueue,
        uniforms: &FrameUniforms,
        color_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
    ) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("clouds"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("clouds"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms
                    .binding(Slot::Clouds, std::mem::size_of::<CloudUniform>() as u64),
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("clouds"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipelines = {
            let device = device.clone();
            Deferred::now(move || {
                let shader = device.create_shader_module(wgpu::include_wgsl!("clouds.wgsl"));
                let targets = |mask| {
                    [Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: mask,
                    })]
                };
                let visible = targets(wgpu::ColorWrites::ALL);
                let hidden = targets(wgpu::ColorWrites::empty());
                let make = |label, with_color: bool, cull: Option<wgpu::Face>| {
                    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                        label: Some(label),
                        layout: Some(&pipeline_layout),
                        vertex: wgpu::VertexState {
                            module: &shader,
                            entry_point: Some("vs_main"),
                            compilation_options: Default::default(),
                            buffers: &[Some(CLOUD_VERTICES)],
                        },
                        primitive: wgpu::PrimitiveState {
                            cull_mode: cull,
                            ..Default::default()
                        },
                        depth_stencil: Some(wgpu::DepthStencilState {
                            format: depth_format,
                            depth_write_enabled: Some(!with_color),
                            depth_compare: Some(wgpu::CompareFunction::LessEqual),
                            stencil: Default::default(),
                            bias: Default::default(),
                        }),
                        multisample: Default::default(),
                        fragment: Some(wgpu::FragmentState {
                            module: &shader,
                            entry_point: Some(if with_color { "fs_main" } else { "fs_depth" }),
                            compilation_options: Default::default(),
                            targets: if with_color { &visible } else { &hidden },
                        }),
                        multiview_mask: None,
                        cache: None,
                    })
                };
                Pipelines {
                    depth: make("cloud depth", false, None),
                    color: make("clouds", true, None),
                    culled_depth: make("cloud depth culled", false, Some(wgpu::Face::Back)),
                    culled_color: make("clouds culled", true, Some(wgpu::Face::Back)),
                }
            })
        };
        Self {
            device: device.clone(),
            queue: queue.clone(),
            pipelines,
            vertices: Self::buffer(device, INITIAL_VERTICES),
            capacity: INITIAL_VERTICES,
            layout,
            group,
            scratch: Vec::new(),
            built: None,
            vertex_count: 0,
            mask: None,
            active: false,
            fancy: true,
            cull: false,
            layer: None,
        }
    }

    pub fn set_layer(&mut self, layer: Option<CloudLayer>) {
        self.layer = layer;
    }

    fn buffer(device: &wgpu::Device, vertices: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cloud vertices"),
            size: vertices as u64 * VERTEX_SIZE,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    pub fn set_mask(&mut self, image: &Image) -> bool {
        match CloudMask::from_image(image) {
            Some(mask) => {
                self.mask = Some(mask);
                self.built = None;
                true
            }
            None => false,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        uniforms: &mut FrameUniforms,
        view_proj: &Mat4,
        eye: Vec3,
        env: &Environment,
        ticks: f64,
        settings: CloudSettings,
        weather: Weather,
    ) {
        let Some(mask) = self.mask.as_ref().filter(|_| {
            settings.enabled && env.dimension == Dimension::Overworld && shown_at(env.far)
        }) else {
            self.active = false;
            return;
        };
        // On 1.21.11 the flat clouds lie in the same cells as the fancy ones (real client's
        // frames of both, oracle run 51201437297); 1.8.9 has a finer grid for them.
        let wide = settings.fancy || self.layer.is_some();
        let cell = cell_size(wide);
        // The 1.21.11 layer reads its texture the other way round, as measured on the real
        // client's frames: `ticks * 0.03` east of the eye and 3.96 south of it.
        let way = if self.layer.is_some() { -1.0 } else { 1.0 };
        let drift = way * drift(ticks);
        let shift = way * z_shift(wide);
        let key = MeshKey {
            center: (
                center_cell(f64::from(eye.x), drift, cell),
                center_cell(f64::from(eye.z), shift, cell),
            ),
            radius: cell_radius(self.layer.map_or(env.far, |layer| layer.reach), cell),
            wide,
            fancy: settings.fancy,
        };
        if self.built != Some(key) {
            build_mesh(
                mask,
                key.center,
                key.radius,
                cell,
                key.fancy,
                &mut self.scratch,
            );
            if self.scratch.len() > self.capacity {
                self.capacity = self.scratch.len().next_power_of_two();
                self.vertices = Self::buffer(&self.device, self.capacity);
            }
            self.queue
                .write_buffer(&self.vertices, 0, bytemuck::cast_slice(&self.scratch));
            self.vertex_count = self.scratch.len() as u32;
            self.built = Some(key);
        }
        self.fancy = settings.fancy;
        self.active = self.vertex_count > 0;
        let color = cloud_color(env.angle, weather);
        let origin = Vec3::new(
            (key.center.0 as f64 * f64::from(cell) + drift - f64::from(eye.x)) as f32,
            (self
                .layer
                .map_or(HEIGHT + LAYER_OFFSET, |layer| layer.height)
                - f64::from(eye.y)) as f32,
            (key.center.1 as f64 * f64::from(cell) + shift - f64::from(eye.z)) as f32,
        );
        self.cull = settings.fancy && !eye_inside_cloud(mask, key.center, -origin, true);
        let uniform = CloudUniform {
            view_proj: (*view_proj * Mat4::from_translation(eye - uniforms.origin()))
                .to_cols_array_2d(),
            color: [color[0], color[1], color[2], ALPHA],
            // A negative end tells the shader to fade the clouds out instead of fogging them.
            fog: [
                env.fog[0],
                env.fog[1],
                env.fog[2],
                self.layer.map_or(env.far, |layer| -layer.reach),
            ],
            offset: [origin.x, origin.y, origin.z, env.far * env.fog_start],
        };
        uniforms.set(Slot::Clouds, bytemuck::bytes_of(&uniform));
    }

    pub(crate) fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    pub(crate) fn is_active(&self) -> bool {
        self.active
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if !self.active {
            return;
        }
        let (depth, color) = if self.cull {
            (&self.pipelines.culled_depth, &self.pipelines.culled_color)
        } else {
            (&self.pipelines.depth, &self.pipelines.color)
        };
        self.draw_with(pass, 0, depth, color);
    }

    pub(crate) fn draw_pack(&self, pass: &mut wgpu::RenderPass<'_>, look: &PackClouds<'_>) {
        let [depth, color] = &look.pipelines[usize::from(self.cull)];
        self.draw_with(pass, look.group, depth, color);
    }

    fn draw_with(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        group: u32,
        depth: &wgpu::RenderPipeline,
        color: &wgpu::RenderPipeline,
    ) {
        if !self.active {
            return;
        }
        pass.set_bind_group(group, &self.group, &[]);
        pass.set_vertex_buffer(
            0,
            self.vertices
                .slice(..u64::from(self.vertex_count) * VERTEX_SIZE),
        );
        if self.fancy {
            pass.set_pipeline(depth);
            pass.draw(0..self.vertex_count, 0..1);
        }
        pass.set_pipeline(color);
        pass.draw(0..self.vertex_count, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daylight::celestial_angle;

    fn mask_from(cells: &[(usize, usize)]) -> CloudMask {
        let mut rgba = vec![0u8; GRID * GRID * 4];
        for &(x, z) in cells {
            rgba[(z * GRID + x) * 4 + 3] = 255;
        }
        CloudMask::from_image(&Image {
            width: GRID as u32,
            height: GRID as u32,
            rgba,
        })
        .unwrap()
    }

    fn mesh(mask: &CloudMask, center: (i64, i64), radius: i32, fancy: bool) -> Vec<CloudVertex> {
        let mut out = Vec::new();
        build_mesh(mask, center, radius, cell_size(fancy), fancy, &mut out);
        out
    }

    fn count(mesh: &[CloudVertex], shade: f32) -> usize {
        mesh.iter().filter(|v| v.shade == shade).count()
    }

    #[test]
    fn mask_reads_the_alpha_channel_and_wraps() {
        let mask = mask_from(&[(0, 0), (255, 255), (3, 7)]);
        assert!(mask.get(0, 0));
        assert!(mask.get(3, 7));
        assert!(!mask.get(7, 3));
        assert!(mask.get(256, 256));
        assert!(mask.get(-1, -1));
        assert!(mask.get(3 + 256 * 5, 7 - 256 * 3));
    }

    #[test]
    fn mask_threshold_splits_half_alpha() {
        let mut rgba = vec![0u8; GRID * GRID * 4];
        rgba[3] = 127;
        rgba[7] = 128;
        let mask = CloudMask::from_image(&Image {
            width: GRID as u32,
            height: GRID as u32,
            rgba,
        })
        .unwrap();
        assert!(!mask.get(0, 0));
        assert!(mask.get(1, 0));
    }

    #[test]
    fn wrong_sized_images_are_rejected() {
        let image = |w: u32, h: u32, len: usize| Image {
            width: w,
            height: h,
            rgba: vec![0; len],
        };
        assert!(CloudMask::from_image(&image(128, 128, 128 * 128 * 4)).is_none());
        assert!(CloudMask::from_image(&image(256, 256, 10)).is_none());
        assert!(CloudMask::from_image(&image(0, 0, 0)).is_none());
    }

    #[test]
    fn clouds_drift_toward_plus_x_at_three_hundredths_of_a_block_per_tick() {
        assert_eq!(drift(0.0), 0.0);
        assert!((drift(100.0) - 3.0).abs() < 1e-12);
        assert!((drift(20.5) - 0.615).abs() < 1e-12);
        assert_eq!(center_cell(5.0, 0.0, CELL), 0);
        assert_eq!(center_cell(5.0, 6.0, CELL), -1);
        assert_eq!(center_cell(-0.5, 0.0, CELL), -1);
        assert_eq!(center_cell(12.0, 0.0, CELL), 1);
        assert_eq!(center_cell(12.0, 0.0, FAST_CELL), 1);
        assert_eq!(center_cell(15.0, 0.0, FAST_CELL), 1);
    }

    #[test]
    fn the_radius_covers_the_render_distance() {
        assert_eq!(cell_radius(192.0, CELL), 17);
        assert!(cell_radius(512.0, CELL) as f32 * CELL >= 512.0);
        assert!(cell_radius(512.0, FAST_CELL) as f32 * FAST_CELL >= 512.0);
    }

    #[test]
    fn one_fast_cell_is_one_quad() {
        let mask = mask_from(&[(0, 0)]);
        let mesh = mesh(&mask, (0, 0), 3, false);
        assert_eq!(mesh.len(), 6);
        assert!(mesh.iter().all(|v| v.pos[1] == 0.0 && v.shade == SHADE_TOP));
    }

    #[test]
    fn one_fancy_cell_is_a_closed_slab() {
        let mask = mask_from(&[(0, 0)]);
        let mesh = mesh(&mask, (0, 0), 3, true);
        assert_eq!(mesh.len(), 36);
        assert_eq!(count(&mesh, SHADE_TOP), 6);
        assert_eq!(count(&mesh, SHADE_BOTTOM), 6);
        assert_eq!(count(&mesh, SHADE_X), 12);
        assert_eq!(count(&mesh, SHADE_Z), 12);
        for v in &mesh {
            if v.shade == SHADE_TOP {
                assert_eq!(v.pos[1], THICKNESS);
            }
            if v.shade == SHADE_BOTTOM {
                assert_eq!(v.pos[1], 0.0);
            }
            assert!((0.0..=THICKNESS).contains(&v.pos[1]));
        }
    }

    #[test]
    fn shading_goes_from_top_to_bottom() {
        const { assert!(SHADE_TOP > SHADE_X && SHADE_X > SHADE_Z && SHADE_Z > SHADE_BOTTOM) };
    }

    #[test]
    fn fast_clouds_use_eight_block_cells_and_fancy_ones_twelve_with_a_sideways_shift() {
        assert_eq!(cell_size(false), 8.0);
        assert_eq!(cell_size(true), 12.0);
        assert_eq!(z_shift(false), 0.0);
        assert!((z_shift(true) - 3.96).abs() < 1e-5);
        assert_eq!(FAST_CELL * GRID as f32, 2048.0);
    }

    #[test]
    fn clouds_vanish_below_four_chunks_of_render_distance() {
        assert!(!shown_at(3.0 * 16.0));
        assert!(shown_at(4.0 * 16.0));
    }

    #[test]
    fn a_row_of_cells_merges_into_one_slab() {
        let mask = mask_from(&[(0, 0), (1, 0), (2, 0)]);
        let mesh = mesh(&mask, (0, 0), 3, true);
        assert_eq!(mesh.len(), 36);
        let xs = mesh.iter().map(|v| v.pos[0]);
        assert_eq!(xs.clone().fold(f32::MAX, f32::min), 0.0);
        assert_eq!(xs.fold(f32::MIN, f32::max), 3.0 * CELL);
    }

    #[test]
    fn a_square_has_no_inner_side_faces() {
        let mask = mask_from(&[(0, 0), (1, 0), (0, 1), (1, 1)]);
        let mesh = mesh(&mask, (0, 0), 3, true);
        assert_eq!(count(&mesh, SHADE_TOP), 12);
        assert_eq!(count(&mesh, SHADE_X), 24);
        assert_eq!(count(&mesh, SHADE_Z), 12);
    }

    #[test]
    fn diagonal_cells_keep_all_their_faces() {
        let mask = mask_from(&[(0, 0), (1, 1)]);
        assert_eq!(mesh(&mask, (0, 0), 3, true).len(), 72);
        assert_eq!(mesh(&mask, (0, 0), 3, false).len(), 12);
    }

    #[test]
    fn an_empty_window_gives_no_geometry() {
        let mask = mask_from(&[(100, 100)]);
        assert!(mesh(&mask, (0, 0), 3, true).is_empty());
        assert_eq!(mesh(&mask, (100, 100), 3, true).len(), 36);
    }

    #[test]
    fn the_window_follows_the_centre_cell() {
        let mask = mask_from(&[(10, 20)]);
        let mesh = mesh(&mask, (8, 19), 4, false);
        assert_eq!(mesh.len(), 6);
        let min_x = mesh.iter().map(|v| v.pos[0]).fold(f32::MAX, f32::min);
        let min_z = mesh.iter().map(|v| v.pos[2]).fold(f32::MAX, f32::min);
        assert_eq!((min_x, min_z), (2.0 * FAST_CELL, FAST_CELL));
    }

    #[test]
    fn meshes_stay_inside_the_window() {
        let mut cells = Vec::new();
        for x in 0..GRID {
            for z in 0..GRID {
                if (x * 7 + z * 13) % 3 == 0 {
                    cells.push((x, z));
                }
            }
        }
        let mask = mask_from(&cells);
        let radius = 5;
        let (low, high) = (-(radius as f32) * CELL, (radius + 1) as f32 * CELL);
        for fancy in [false, true] {
            let mesh = mesh(&mask, (40, 90), radius, fancy);
            assert!(!mesh.is_empty());
            assert_eq!(mesh.len() % 6, 0);
            for v in &mesh {
                assert!(v.pos[0] >= low && v.pos[0] <= high);
                assert!(v.pos[2] >= low && v.pos[2] <= high);
            }
        }
    }

    #[test]
    fn fancy_faces_wind_counter_clockwise_seen_from_outside() {
        let mut cells = Vec::new();
        for x in 0..GRID {
            for z in 0..GRID {
                if (x * 7 + z * 13) % 3 == 0 || (x + z) % 5 == 0 {
                    cells.push((x, z));
                }
            }
        }
        let mask = mask_from(&cells);
        let mesh = mesh(&mask, (40, 90), 6, true);
        assert!(!mesh.is_empty());
        for tri in mesh.chunks(3) {
            let [a, b, c] = [tri[0].pos, tri[1].pos, tri[2].pos].map(Vec3::from);
            let normal = (b - a).cross(c - a);
            let mid = (a + b + c) / 3.0;
            let inside = mid - normal.normalize() * 0.01;
            let cell = (
                40 + (inside.x / CELL).floor() as i64,
                90 + (inside.z / CELL).floor() as i64,
            );
            let within = (0.0..=THICKNESS).contains(&inside.y) && mask.get(cell.0, cell.1);
            assert!(within, "face at {mid:?} points into the cloud");
        }
    }

    #[test]
    fn the_eye_counts_as_inside_only_within_a_filled_cell() {
        let mask = mask_from(&[(0, 0)]);
        let inside = |x, y, z| eye_inside_cloud(&mask, (0, 0), Vec3::new(x, y, z), true);
        assert!(inside(6.0, 2.0, 6.0));
        assert!(inside(6.0, THICKNESS + 0.05, 6.0));
        assert!(inside(-0.05, 2.0, 6.0));
        assert!(!inside(6.0, THICKNESS + 1.0, 6.0));
        assert!(!inside(-1.0, 2.0, 6.0));
        assert!(!inside(18.0, 2.0, 6.0));
        assert!(!inside(6.0, -1.0, 6.0));
    }

    #[test]
    fn noon_clouds_are_white_and_night_clouds_dark_grey_blue() {
        let noon = cloud_color(celestial_angle(6000.0), Weather::default());
        assert_eq!(noon, [1.0, 1.0, 1.0]);
        let night = cloud_color(celestial_angle(18000.0), Weather::default());
        assert!((night[0] - 0.1).abs() < 1e-5 && (night[2] - 0.15).abs() < 1e-5);
        assert!(night[2] > night[0]);
    }

    #[test]
    fn sunset_clouds_lean_orange() {
        let angle = celestial_angle(12000.0);
        let dusk = cloud_color(angle, Weather::default());
        assert!(dusk[0] > dusk[2], "{dusk:?}");
        assert!(dusk[0] > dusk[1]);
        assert!(dusk[2] < brightness(angle) * 0.85 + 0.15);
    }

    #[test]
    fn rain_and_thunder_darken_the_clouds() {
        let angle = celestial_angle(6000.0);
        let weather = |rain, thunder| cloud_color(angle, Weather { rain, thunder });
        let dry = weather(0.0, 0.0);
        let rain = weather(1.0, 0.0);
        let storm = weather(1.0, 1.0);
        assert!(rain[0] < dry[0] && storm[0] < rain[0]);
        let half = weather(0.5, 0.0);
        assert!(half[0] < dry[0] && half[0] > rain[0]);
        assert_eq!(weather(9.0, -3.0), rain);
    }

    #[test]
    fn default_settings_show_fancy_clouds() {
        let settings = CloudSettings::default();
        assert!(settings.enabled && settings.fancy);
        assert_eq!(
            Weather::default(),
            Weather {
                rain: 0.0,
                thunder: 0.0
            }
        );
    }
}
